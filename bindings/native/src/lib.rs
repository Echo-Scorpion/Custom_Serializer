//! A schema-driven General codec. The core crate owns the wire format.
use custom_serializer::{Cells, Error, Kind, Limits, Template, Value};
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
        rows: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        // Never hold a lock while calling into Python. Concurrent calls use
        // independent buffers, and returned bytes never alias retained storage.
        let mut out = self
            .spare
            .try_lock()
            .map(|mut b| std::mem::take(&mut *b))
            .unwrap_or_default();
        if let Ok(list) = rows.cast_exact::<PyList>() {
            self.template.try_encode_into(
                list.len(),
                &mut out,
                Limits::portable(),
                |i, cells| -> Result<(), Failure> {
                    self.row(&list.get_item(i)?, cells)?;
                    Ok(())
                },
            )
        } else if let Ok(tuple) = rows.cast_exact::<PyTuple>() {
            self.template.try_encode_into(
                tuple.len(),
                &mut out,
                Limits::portable(),
                |i, cells| -> Result<(), Failure> {
                    self.row(&tuple.as_slice()[i], cells)?;
                    Ok(())
                },
            )
        } else {
            return Err(PyTypeError::new_err("expected list or tuple"));
        }
        .map_err(|failure| failure.0)?;
        let result = PyBytes::new(py, &out);
        out.clear();
        if let Ok(mut spare) = self.spare.try_lock() {
            *spare = out;
        }
        Ok(result)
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
        self.write(py, rows)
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
    module.add("BACKEND_API", 1)?;
    module.add_class::<Codec>()
}
