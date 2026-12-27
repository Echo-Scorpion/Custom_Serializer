//! A schema-driven General codec. The core crate owns the wire format.
use custom_serializer::{Cells, Checkpoint, Error, Kind, Limits, Template, Value};
use pyo3::exceptions::{PyTypeError, PyValueError};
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
fn emit(cells: &mut Cells<'_, '_>, kind: Kind, item: &Bound<'_, PyAny>) -> PyResult<()> {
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
    spare: Mutex<Vec<u8>>,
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
    fn row(&self, input: &Bound<'_, PyAny>, cells: &mut Cells<'_, '_>) -> PyResult<()> {
        let row = input.cast_exact::<PyDict>()?;
        pyo3::sync::critical_section::with_critical_section(row, || self.write_dict(row, cells))
    }

    fn write_dict(&self, row: &Bound<'_, PyDict>, cells: &mut Cells<'_, '_>) -> PyResult<()> {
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
                    emit(cells, fields[prefix].kind, &value)?;
                    prefix += 1;
                } else {
                    ordered = false;
                }
            }
        }
        let mut found = prefix;
        for (field, key) in fields[prefix..].iter().zip(&self.names[prefix..]) {
            if let Some(item) = row.get_item(key.bind(py))? {
                emit(cells, field.kind, &item)?;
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

    fn replacement(&self, pair: &Bound<'_, PyAny>, cells: &mut Cells<'_, '_>) -> PyResult<usize> {
        // Common case without a Python iterator or a second list of records.
        if let Ok(pair) = pair.cast::<PyTuple>() {
            if let [index, row] = pair.as_slice() {
                let position = index.cast_exact::<PyInt>()?.extract()?;
                self.row(row, cells)?;
                return Ok(position);
            }
        } else {
            let mut it = pair.try_iter()?;
            if let (Some(index), Some(row), None) = (
                it.next().transpose()?,
                it.next().transpose()?,
                it.next().transpose()?,
            ) {
                let position = index.cast_exact::<PyInt>()?.extract()?;
                self.row(&row, cells)?;
                return Ok(position);
            }
        }
        Err(PyValueError::new_err("expected position and record"))
    }
}

#[pymethods]
impl Codec {
    #[new]
    fn new(py: Python<'_>, template: &[u8], names: Vec<String>) -> PyResult<Self> {
        let template = Template::from_bytes(template).map_err(invalid)?;
        if names.len() != template.fields().len()
            || names
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != names.len()
        {
            return Err(PyValueError::new_err("invalid names"));
        }
        let names = names
            .iter()
            .map(|name| PyString::intern(py, name).unbind())
            .collect();
        Ok(Self {
            template,
            names,
            spare: Mutex::new(Vec::new()),
        })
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
        let frame = packet
            .get(offset..)
            .ok_or_else(|| PyValueError::new_err("short frame"))?;
        let rows = PyList::empty(py);
        self.template
            .try_decode(frame, Limits::portable(), |values| -> Result<(), Failure> {
                let row = PyDict::new(py);
                for (key, &value) in self.names.iter().zip(values) {
                    let key = key.bind(py);
                    match value {
                        Value::Missing => continue,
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
            })
            .map_err(|failure| failure.0)?;
        Ok(rows)
    }
}

#[pymodule]
fn _custom_serializer_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("BACKEND_API", 2)?;
    module.add_class::<Codec>()
}
