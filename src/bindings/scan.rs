//! Check General data without constructing cells. A required run has
//! one validation rule and can be checked as a contiguous block.
use crate::wire::{absent, take, variable};
use crate::{Error, Field, Kind, Limits, Mode, Result};

#[derive(Debug)]
pub(super) struct Scan(Vec<Step>);

#[derive(Clone, Copy, Debug)]
struct Step {
    rule: Rule,
    mode: Mode,
    // Byte count for a scalar run, declared byte limit for text/bytes.
    size: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    Scalar(Scalar),
    Text,
    Bytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scalar {
    Integer,
    Flag,
    Single,
    Double,
}

impl Scan {
    pub(super) fn compile(fields: &[Field]) -> Self {
        let mut steps = Vec::<Step>::with_capacity(fields.len());
        for &field in fields {
            let rule = match field.kind {
                Kind::Bool => Rule::Scalar(Scalar::Flag),
                Kind::F32 => Rule::Scalar(Scalar::Single),
                Kind::F64 => Rule::Scalar(Scalar::Double),
                Kind::Text => Rule::Text,
                Kind::Bytes => Rule::Bytes,
                _ => Rule::Scalar(Scalar::Integer),
            };
            let size = match field.kind.width() {
                Some(width) => {
                    // The template caps fields at 1024 and scalars at 8 bytes.
                    if let Some(last) = steps.last_mut() {
                        if field.mode == Mode::Required
                            && last.mode == Mode::Required
                            && last.rule == rule
                        {
                            last.size += width as u32;
                            continue;
                        }
                    }
                    width as u32
                }
                None => field.max_len,
            };
            steps.push(Step {
                rule,
                mode: field.mode,
                size,
            });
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
        // A single required scalar run spans all rows. The header check
        // already bounded this multiplication by the payload size.
        if let [Step {
            rule: Rule::Scalar(rule),
            mode: Mode::Required,
            size: width,
        }] = self.0.as_slice()
        {
            let width = *width as usize;
            rule.run(&mut data, count * width)?;
            if let Some(offsets) = ends {
                offsets.extend((1..=count).map(|i| (i * width) as u32));
            }
        } else {
            for _ in 0..count {
                for &step in &self.0 {
                    if step.mode != Mode::Required && absent(&mut data, step.mode)?.is_some() {
                        continue;
                    }
                    match step.rule {
                        Rule::Text | Rule::Bytes => {
                            let bytes = variable(&mut data, step.size, limits)?;
                            if step.rule == Rule::Text
                                && !bytes.is_ascii()
                                && core::str::from_utf8(bytes).is_err()
                            {
                                return Err(Error::Invalid("UTF-8"));
                            }
                        }
                        Rule::Scalar(rule) => rule.run(&mut data, step.size as usize)?,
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

impl Scalar {
    #[inline]
    fn run(self, data: &mut &[u8], width: usize) -> Result<()> {
        // When a variable field consumed too much space, complete scalar
        // cells still take precedence over the subsequent truncation.
        let block = data.get(..width).unwrap_or(data);
        let bad = match self {
            Self::Integer => false,
            Self::Flag => {
                if block.iter().fold(0, |seen, &byte| seen | byte) > 1 {
                    return Err(Error::Invalid("boolean"));
                }
                false
            }
            Self::Single => block.chunks_exact(4).fold(false, |bad, b| {
                bad | !f32::from_le_bytes(b.try_into().unwrap()).is_finite()
            }),
            Self::Double => block.chunks_exact(8).fold(false, |bad, b| {
                bad | !f64::from_le_bytes(b.try_into().unwrap()).is_finite()
            }),
        };
        if bad {
            return Err(Error::Invalid("non-finite number"));
        }
        take(data, width)?;
        Ok(())
    }
}
