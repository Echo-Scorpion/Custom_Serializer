//! Validate General frames without building a Value for every scalar.
use crate::layout::GENERAL;
use crate::wire::{get, take};
use crate::{Error, Field, Kind, Limits, Mode, Result};

#[derive(Debug)]
pub(super) struct Scan(Vec<Step>);

#[derive(Debug)]
enum Step {
    Run(Check, usize),
    Cell(Field),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Check {
    Integer,
    Flag,
    Single,
    Double,
}

impl Scan {
    pub(super) fn compile(fields: &[Field]) -> Self {
        let mut steps = Vec::new();
        for &field in fields {
            let Some(width) = field.kind.width().filter(|_| field.mode == Mode::Required) else {
                steps.push(Step::Cell(field));
                continue;
            };
            let check = match field.kind {
                Kind::Bool => Check::Flag,
                Kind::F32 => Check::Single,
                Kind::F64 => Check::Double,
                _ => Check::Integer,
            };
            // The portable template caps fields at 1024 and scalars at 8 bytes.
            if let Some(Step::Run(last, bytes)) = steps.last_mut() {
                if *last == check {
                    *bytes += width;
                    continue;
                }
            }
            steps.push(Step::Run(check, width));
        }
        Self(steps)
    }

    pub(super) fn validate(
        &self,
        mut data: &[u8],
        count: usize,
        limits: Limits,
        mut ends: Option<&mut Vec<u32>>,
    ) -> Result<()> {
        if let Some(offsets) = &mut ends {
            limits.storage::<u32>(count)?;
            offsets.try_reserve_exact(count)?;
        }
        let size = data.len();
        // The caller checked the count, the minimum row width and the
        // u32 payload length. A single required run spans all rows.
        if let [Step::Run(check, width)] = self.0.as_slice() {
            check.run(&mut data, count * width)?;
            if let Some(offsets) = ends {
                offsets.extend((1..=count).map(|i| (i * width) as u32));
            }
        } else {
            for _ in 0..count {
                for step in &self.0 {
                    match step {
                        Step::Run(check, bytes) => check.run(&mut data, *bytes)?,
                        Step::Cell(field) => {
                            get::<GENERAL>(&mut data, *field, limits)?;
                        }
                    }
                }
                if let Some(offsets) = &mut ends {
                    offsets.push((size - data.len()) as u32);
                }
            }
        }
        if !data.is_empty() {
            return Err(Error::Invalid("trailing bytes"));
        }
        Ok(())
    }
}

impl Check {
    #[inline]
    fn run(self, data: &mut &[u8], width: usize) -> Result<()> {
        // If a preceding variable field left a short run, validate its
        // complete cells first. Keep the cell reader's first error.
        let block = data.get(..width).unwrap_or(data);
        let valid = match self {
            Self::Integer => true,
            Self::Flag => {
                if block.iter().any(|n| *n > 1) {
                    return Err(Error::Invalid("boolean"));
                }
                true
            }
            Self::Single => block
                .chunks_exact(4)
                .all(|b| f32::from_le_bytes(b.try_into().unwrap()).is_finite()),
            Self::Double => block
                .chunks_exact(8)
                .all(|b| f64::from_le_bytes(b.try_into().unwrap()).is_finite()),
        };
        if !valid {
            return Err(Error::Invalid("non-finite number"));
        }
        take(data, width)?;
        Ok(())
    }
}
