//! Schema-driven row conversion. The core crate owns the wire format.
use custom_serializer::{
    Cells, Checkpoint, ColumnData, ColumnInput, Error, Kind, Limits, Mode, PreparedBatch,
    RowSelection, Template, Value,
};
use pyo3::exceptions::{PyMemoryError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use std::sync::Mutex;

fn invalid(error: Error) -> PyErr {
    PyValueError::new_err(error.to_string())
}

struct Failure(PyErr);
impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self(invalid(error))
    }
}
impl From<PyErr> for Failure {
    fn from(error: PyErr) -> Self {
        Self(error)
    }
}

#[inline]
fn emit<const L: u8>(
    cells: &mut Cells<'_, '_, L>,
    kind: Kind,
    accept_int: bool,
    item: &Bound<'_, PyAny>,
) -> PyResult<()> {
    macro_rules! int {
        ($ty:ident) => {
            Value::$ty(item.cast_exact::<PyInt>()?.extract()?)
        };
    }
    let value = if item.is_none() {
        Value::Null
    } else {
        match kind {
            Kind::U8 => int!(U8),
            Kind::U16 => int!(U16),
            Kind::U32 => int!(U32),
            Kind::U64 => int!(U64),
            Kind::I8 => int!(I8),
            Kind::I16 => int!(I16),
            Kind::I32 => int!(I32),
            Kind::I64 => int!(I64),
            Kind::Bool => Value::Bool(item.cast_exact::<PyBool>()?.is_true()),
            Kind::F32 => Value::F32(item.cast_exact::<PyFloat>()?.value() as f32),
            Kind::F64 if accept_int && item.is_exact_instance_of::<PyInt>() => {
                let n = item.extract::<i64>()?;
                if n.unsigned_abs() >= 1 << 53 {
                    return Err(PyValueError::new_err("integer range"));
                }
                Value::F64(n as f64)
            }
            Kind::F64 => Value::F64(item.cast_exact::<PyFloat>()?.value()),
            Kind::Text => Value::Text(item.cast_exact::<PyString>()?.to_str()?),
            Kind::Bytes => Value::Bytes(item.cast_exact::<PyBytes>()?.as_bytes()),
        }
    };
    cells.push(value).map_err(invalid)
}

#[pyclass(frozen)]
struct Codec {
    template: Template,
    names: Vec<Py<PyString>>,
    complete: Option<CompleteRow>,
    integer_inputs: Vec<bool>,
    spare: Mutex<Vec<u8>>,
}

// Cloning a dictionary with the right keys avoids growing it several times.
// Never delete keys from a copy for a sparse row. This would retain space
// for all omitted entries and penalize small lookups.
struct CompleteRow {
    prototype: Py<PyDict>,
    optional: Vec<usize>,
}

impl CompleteRow {
    fn includes_all(&self, values: &[Value<'_>]) -> bool {
        self.optional
            .iter()
            .all(|&i| !matches!(values[i], Value::Missing))
    }
}

#[pyclass(frozen)]
struct Prepared {
    batch: PreparedBatch,
}

#[pyclass(frozen)]
struct Order {
    positions: Vec<usize>,
}

#[pymethods]
impl Order {
    fn __len__(&self) -> usize {
        self.positions.len()
    }
}

impl Prepared {
    fn positions(positions: &Bound<'_, PyTuple>) -> PyResult<Vec<usize>> {
        if positions.len() > Limits::portable().max_rows {
            return Err(PyValueError::new_err("row limit"));
        }
        let mut indices = Vec::new();
        indices
            .try_reserve_exact(positions.len())
            .map_err(|_| PyMemoryError::new_err("position storage"))?;
        for position in positions.as_slice() {
            indices.push(position.cast_exact::<PyInt>()?.extract()?);
        }
        Ok(indices)
    }

    fn send<'py>(
        &self,
        py: Python<'py>,
        indices: &[usize],
        identity: Option<(u64, u64)>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let page = self.batch.select(indices).map_err(invalid)?;
        Self::write_page(py, page, identity)
    }

    fn write_page<'py>(
        py: Python<'py>,
        page: RowSelection<'_>,
        identity: Option<(u64, u64)>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let page = match identity {
            Some((stream, revision)) => page.snapshot(stream, revision).map_err(invalid)?,
            None => page,
        };
        PyBytes::new_with(py, page.byte_len(), |bytes| {
            page.write_exact(bytes).map_err(invalid)
        })
    }
}

#[pymethods]
impl Prepared {
    fn __len__(&self) -> usize {
        self.batch.len()
    }

    #[getter]
    fn layout(&self) -> PyResult<u8> {
        custom_serializer::Layout::peek(self.batch.as_bytes())
            .map(|layout| layout as u8)
            .map_err(invalid)
    }

    #[getter]
    fn allocated_bytes(&self) -> usize {
        self.batch.allocated_bytes()
    }

    fn changes<'py>(
        &self,
        py: Python<'py>,
        base: (u64, u64, usize),
        revision: u64,
        positions: &Bound<'_, PyTuple>,
        source: Option<&Bound<'_, PyTuple>>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let base = Checkpoint {
            stream: base.0,
            revision: base.1,
            count: base.2,
        };
        if source.is_none() && base.count != self.batch.len() {
            return Err(invalid(Error::SnapshotMismatch));
        }
        let targets = Self::positions(positions)?;
        let indices = source.map(Self::positions).transpose()?;
        let rows = self
            .batch
            .select(indices.as_deref().unwrap_or(&targets))
            .map_err(invalid)?;
        let delta = rows.delta(base, revision, &targets).map_err(invalid)?;
        PyBytes::new_with(py, delta.byte_len(), |bytes| {
            delta.write_exact(bytes).map_err(invalid)
        })
    }

    fn replaced(&self, positions: &Bound<'_, PyTuple>, patch: &Self) -> PyResult<Self> {
        let positions = Self::positions(positions)?;
        Ok(Self {
            batch: self
                .batch
                .replaced(&positions, &patch.batch)
                .map_err(invalid)?,
        })
    }

    fn select<'py>(
        &self,
        py: Python<'py>,
        positions: &Bound<'py, PyTuple>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        self.send(py, &Self::positions(positions)?, None)
    }

    fn snapshot<'py>(
        &self,
        py: Python<'py>,
        stream: u64,
        revision: u64,
        positions: &Bound<'py, PyTuple>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        self.send(py, &Self::positions(positions)?, Some((stream, revision)))
    }

    fn span<'py>(
        &self,
        py: Python<'py>,
        start: usize,
        stop: usize,
        identity: Option<(u64, u64)>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let page = self.batch.select_range(start..stop).map_err(invalid)?;
        Self::write_page(py, page, identity)
    }

    fn order(&self, positions: &Bound<'_, PyTuple>) -> PyResult<Order> {
        let positions = Self::positions(positions)?;
        if positions.iter().any(|&i| i >= self.batch.len()) {
            return Err(PyValueError::new_err("row position"));
        }
        Ok(Order { positions })
    }

    fn page<'py>(
        &self,
        py: Python<'py>,
        order: &Order,
        start: usize,
        stop: usize,
        identity: Option<(u64, u64)>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let indices = order
            .positions
            .get(start..stop)
            .ok_or_else(|| PyValueError::new_err("page bounds"))?;
        self.send(py, indices, identity)
    }
}

enum Batch<'a, 'py> {
    List(&'a Bound<'py, PyList>),
    Tuple(&'a Bound<'py, PyTuple>),
}
impl<'a, 'py> Batch<'a, 'py> {
    fn new(source: &'a Bound<'py, PyAny>) -> PyResult<Self> {
        if let Ok(list) = source.cast_exact::<PyList>() {
            Ok(Self::List(list))
        } else if let Ok(tuple) = source.cast_exact::<PyTuple>() {
            Ok(Self::Tuple(tuple))
        } else {
            Err(PyTypeError::new_err("expected list or tuple"))
        }
    }
    fn len(&self) -> usize {
        match self {
            Self::List(v) => v.len(),
            Self::Tuple(v) => v.len(),
        }
    }
    fn get(&self, i: usize) -> PyResult<Bound<'py, PyAny>> {
        match self {
            Self::List(v) => v.get_item(i),
            Self::Tuple(v) => v.get_item(i),
        }
    }
}

impl Codec {
    fn row<const L: u8>(
        &self,
        input: &Bound<'_, PyAny>,
        cells: &mut Cells<'_, '_, L>,
    ) -> PyResult<()> {
        let row = input.cast_exact::<PyDict>()?;
        pyo3::sync::critical_section::with_critical_section(row, || self.write_dict(row, cells))
    }

    fn write_dict<const L: u8>(
        &self,
        row: &Bound<'_, PyDict>,
        cells: &mut Cells<'_, '_, L>,
    ) -> PyResult<()> {
        let py = row.py();
        let fields = self.template.fields();
        if row.len() > fields.len() {
            return Err(PyValueError::new_err("extra field"));
        }
        // Exploit the common ordered prefix, including on freshly parsed
        // dictionaries. Check the key type before any name-based lookup.
        let mut prefix = 0;
        let mut ordered = true;
        for (key, value) in row.iter() {
            let key = key.cast_exact::<PyString>()?;
            if ordered {
                let expected = self.names[prefix].bind(py);
                if key.is(expected) || key.to_str()? == expected.to_str()? {
                    emit(
                        cells,
                        fields[prefix].kind,
                        self.integer_inputs[prefix],
                        &value,
                    )?;
                    prefix += 1;
                } else {
                    ordered = false;
                }
            }
        }
        let mut found = prefix;
        for (i, field) in fields.iter().enumerate().skip(prefix) {
            let key = &self.names[i];
            if let Some(item) = row.get_item(key.bind(py))? {
                emit(cells, field.kind, self.integer_inputs[i], &item)?;
                found += 1;
            } else {
                cells.push(Value::Missing).map_err(invalid)?;
            }
        }
        if found != row.len() {
            return Err(PyValueError::new_err("extra field"));
        }
        Ok(())
    }

    fn write<'py>(
        &self,
        py: Python<'py>,
        build: impl FnOnce(&mut Vec<u8>) -> Result<(), Failure>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        // Never hold a lock while calling into Python. Concurrent calls use
        // independent buffers, and returned bytes never alias retained storage.
        let mut out = self
            .spare
            .try_lock()
            .map(|mut b| std::mem::take(&mut *b))
            .unwrap_or_default();
        let result = build(&mut out)
            .map(|()| PyBytes::new(py, &out))
            .map_err(|failure| failure.0);
        out.clear();
        if let Ok(mut spare) = self.spare.try_lock() {
            *spare = out;
        }
        result
    }

    fn read<'py>(
        &self,
        py: Python<'py>,
        packet: &[u8],
        offset: usize,
        compact: bool,
    ) -> PyResult<Bound<'py, PyList>> {
        let frame = packet
            .get(offset..)
            .ok_or_else(|| PyValueError::new_err("short frame"))?;
        let rows = PyList::empty(py);
        let visit = |values: &[Value<'_>]| -> Result<(), Failure> {
            let complete = self
                .complete
                .as_ref()
                .filter(|row| row.includes_all(values));
            let row = match complete {
                Some(row) => row.prototype.bind(py).copy()?,
                None => PyDict::new(py),
            };
            for (key, &value) in self.names.iter().zip(values) {
                let key = key.bind(py);
                match value {
                    Value::Missing => continue,
                    Value::Null if complete.is_some() => continue,
                    Value::Null => row.set_item(key, py.None()),
                    Value::U8(n) => row.set_item(key, n),
                    Value::U16(n) => row.set_item(key, n),
                    Value::U32(n) => row.set_item(key, n),
                    Value::U64(n) => row.set_item(key, n),
                    Value::I8(n) => row.set_item(key, n),
                    Value::I16(n) => row.set_item(key, n),
                    Value::I32(n) => row.set_item(key, n),
                    Value::I64(n) => row.set_item(key, n),
                    Value::F32(n) => row.set_item(key, n),
                    Value::F64(n) => row.set_item(key, n),
                    Value::Bool(b) => row.set_item(key, b),
                    Value::Text(s) => row.set_item(key, s),
                    Value::Bytes(b) => row.set_item(key, PyBytes::new(py, b)),
                }?;
            }
            rows.append(row)?;
            Ok(())
        };
        if compact {
            self.template
                .compact()
                .try_decode(frame, Limits::portable(), visit)
        } else {
            self.template.try_decode(frame, Limits::portable(), visit)
        }
        .map_err(|failure| failure.0)?;
        Ok(rows)
    }

    fn replacement(&self, pair: &Bound<'_, PyAny>, cells: &mut Cells<'_, '_>) -> PyResult<usize> {
        // Common case without a Python iterator or a second list of records.
        if let Ok(pair) = pair.cast_exact::<PyTuple>() {
            if let [index, row] = pair.as_slice() {
                let position = index.cast_exact::<PyInt>()?.extract()?;
                self.row(row, cells)?;
                return Ok(position);
            }
        } else if let Ok(pair) = pair.cast_exact::<PyList>() {
            if pair.len() == 2 {
                let position = pair.get_item(0)?.cast_exact::<PyInt>()?.extract()?;
                self.row(&pair.get_item(1)?, cells)?;
                return Ok(position);
            }
        }
        Err(PyValueError::new_err("expected position and record"))
    }
}

#[pymethods]
impl Codec {
    #[new]
    #[pyo3(signature = (template, names, integer_inputs=None))]
    fn new(
        py: Python<'_>,
        template: &[u8],
        names: Vec<String>,
        integer_inputs: Option<Vec<bool>>,
    ) -> PyResult<Self> {
        let template = Template::from_bytes(template).map_err(invalid)?;
        let integer_inputs = integer_inputs.unwrap_or_else(|| vec![false; template.fields().len()]);
        if names.len() != template.fields().len()
            || names.len() != integer_inputs.len()
            || template
                .fields()
                .iter()
                .zip(&integer_inputs)
                .any(|(field, &accept)| accept && field.kind != Kind::F64)
            || names
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != names.len()
        {
            return Err(PyValueError::new_err("invalid names"));
        }
        let names: Vec<_> = names
            .iter()
            .map(|name| PyString::intern(py, name).unbind())
            .collect();
        // Small dicts fit the initial allocation. The first growth point
        // (six entries) also separated wins and losses in paired trials.
        let complete = if names.len() >= 6 {
            let prototype = PyDict::new(py);
            let mut optional = Vec::new();
            for (i, name) in names.iter().enumerate() {
                prototype.set_item(name.bind(py), py.None())?;
                if template.fields()[i].mode == Mode::Optional {
                    optional.push(i);
                }
            }
            Some(CompleteRow {
                prototype: prototype.unbind(),
                optional,
            })
        } else {
            None
        };
        Ok(Self {
            template,
            names,
            complete,
            integer_inputs,
            spare: Mutex::new(Vec::new()),
        })
    }

    fn encode_columns<'py>(
        &self,
        py: Python<'py>,
        count: usize,
        columns: &Bound<'py, PyTuple>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        fn optional<'a>(part: &'a Bound<'_, PyAny>) -> PyResult<Option<&'a [u8]>> {
            if part.is_none() {
                return Ok(None);
            }
            Ok(Some(part.cast_exact::<PyBytes>()?.as_bytes()))
        }

        // ColumnInput is an immutable named tuple. Borrow only the tuple's
        // slots and exact bytes objects, never a mutable buffer or a view.
        let fields = self.template.fields();
        if columns.len() != fields.len() {
            return Err(invalid(Error::SchemaMismatch));
        }
        let mut inputs = Vec::with_capacity(fields.len());
        for (column, field) in columns.as_slice().iter().zip(fields) {
            let [id, kind, values, offsets, tags] = column.cast::<PyTuple>()?.as_slice() else {
                return Err(invalid(Error::SchemaMismatch));
            };
            if id.cast_exact::<PyInt>()?.extract::<u16>()? != field.id
                || kind.is_exact_instance_of::<PyBool>()
                || kind.cast::<PyInt>()?.extract::<u8>()? != field.kind as u8
            {
                return Err(invalid(Error::SchemaMismatch));
            }
            let mut input = ColumnInput::new(
                field.id,
                ColumnData::LittleEndian {
                    kind: field.kind,
                    values: values.cast_exact::<PyBytes>()?.as_bytes(),
                    offsets: optional(offsets)?,
                },
            );
            if let Some(tags) = optional(tags)? {
                input = input.with_tags(tags)
            }
            inputs.push(input);
        }
        self.write(py, |out| {
            self.template
                .encode_columns_into(count, &inputs, out, Limits::portable())?;
            Ok(())
        })
    }

    fn validate_frame(&self, frame: &[u8]) -> PyResult<usize> {
        self.template
            .validate_frame(frame, Limits::portable())
            .map_err(invalid)
    }

    fn prepare_frame(&self, frame: &[u8]) -> PyResult<Prepared> {
        let batch = self
            .template
            .prepare_frame(frame, Limits::portable())
            .map_err(invalid)?;
        Ok(Prepared { batch })
    }

    fn validate_compact_frame(&self, frame: &[u8]) -> PyResult<usize> {
        self.template
            .compact()
            .validate_frame(frame, Limits::portable())
            .map_err(invalid)
    }

    fn prepare_compact_frame(&self, frame: &[u8]) -> PyResult<Prepared> {
        let batch = self
            .template
            .compact()
            .prepare_frame(frame, Limits::portable())
            .map_err(invalid)?;
        Ok(Prepared { batch })
    }

    fn prepare(&self, rows: &Bound<'_, PyAny>) -> PyResult<Prepared> {
        let rows = Batch::new(rows)?;
        let batch = self
            .template
            .try_prepare(
                rows.len(),
                Limits::portable(),
                |i, cells| -> Result<(), Failure> {
                    self.row(&rows.get(i)?, cells)?;
                    Ok(())
                },
            )
            .map_err(|failure| failure.0)?;
        Ok(Prepared { batch })
    }

    fn prepare_compact(&self, rows: &Bound<'_, PyAny>) -> PyResult<Prepared> {
        let rows = Batch::new(rows)?;
        let batch = self
            .template
            .try_prepare_compact(
                rows.len(),
                Limits::portable(),
                |i, cells| -> Result<(), Failure> {
                    self.row(&rows.get(i)?, cells)?;
                    Ok(())
                },
            )
            .map_err(|failure| failure.0)?;
        Ok(Prepared { batch })
    }

    fn encode<'py>(
        &self,
        py: Python<'py>,
        rows: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let rows = Batch::new(rows)?;
        self.write(py, |out| {
            self.template
                .try_encode_into(rows.len(), out, Limits::portable(), |i, cells| {
                    self.row(&rows.get(i)?, cells)?;
                    Ok(())
                })
        })
    }

    fn snapshot<'py>(
        &self,
        py: Python<'py>,
        stream: u64,
        revision: u64,
        rows: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let rows = Batch::new(rows)?;
        let page = Checkpoint {
            stream,
            revision,
            count: rows.len(),
        };
        self.write(py, |out| {
            self.template
                .try_encode_snapshot_into(page, out, Limits::portable(), |i, cells| {
                    self.row(&rows.get(i)?, cells)?;
                    Ok(())
                })
        })
    }

    fn encode_compact<'py>(
        &self,
        py: Python<'py>,
        rows: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let rows = Batch::new(rows)?;
        self.write(py, |out| {
            self.template.compact().try_encode_into(
                rows.len(),
                out,
                Limits::portable(),
                |i, cells| {
                    self.row(&rows.get(i)?, cells)?;
                    Ok(())
                },
            )
        })
    }

    fn snapshot_compact<'py>(
        &self,
        py: Python<'py>,
        stream: u64,
        revision: u64,
        rows: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let rows = Batch::new(rows)?;
        let page = Checkpoint {
            stream,
            revision,
            count: rows.len(),
        };
        self.write(py, |out| {
            self.template.compact().try_encode_snapshot_into(
                page,
                out,
                Limits::portable(),
                |i, cells| {
                    self.row(&rows.get(i)?, cells)?;
                    Ok(())
                },
            )
        })
    }

    fn changes<'py>(
        &self,
        py: Python<'py>,
        stream: u64,
        base: u64,
        count: usize,
        revision: u64,
        replacements: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let rows = Batch::new(replacements)?;
        let page = Checkpoint {
            stream,
            revision: base,
            count,
        };
        self.write(py, |out| {
            self.template.try_encode_changes_into(
                page,
                revision,
                rows.len(),
                out,
                Limits::portable(),
                |i, cells| Ok(self.replacement(&rows.get(i)?, cells)?),
            )
        })
    }

    fn decode<'py>(
        &self,
        py: Python<'py>,
        packet: &[u8],
        offset: usize,
    ) -> PyResult<Bound<'py, PyList>> {
        self.read(py, packet, offset, false)
    }

    fn decode_compact<'py>(
        &self,
        py: Python<'py>,
        packet: &[u8],
        offset: usize,
    ) -> PyResult<Bound<'py, PyList>> {
        self.read(py, packet, offset, true)
    }
}

#[pymodule]
fn _custom_serializer_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("BACKEND_API", 12)?;
    module.add_class::<Codec>()
}
