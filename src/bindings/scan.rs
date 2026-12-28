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
    // Required integers immediately before this check are unconstrained.
    // A single read covers the prefix and the checked cell.
    prefix: u16,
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
            let prefix = if matches!(rule, Rule::Scalar(_))
                && field.mode == Mode::Required
                && steps.last().is_some_and(|s| {
                    s.rule == Rule::Scalar(Scalar::Integer) && s.mode == Mode::Required
                }) {
                steps.pop().unwrap().size as u16
            } else {
                0
            };
            steps.push(Step {
                rule,
                mode: field.mode,
                size,
                prefix,
            });
        }
        Self(steps)
    }

    fn single_run(&self) -> Option<(Scalar, usize)> {
        match self.0.as_slice() {
            [Step {
                rule: Rule::Scalar(rule),
                mode: Mode::Required,
                size,
                prefix: 0,
            }] => Some((*rule, *size as usize)),
            _ => None,
        }
    }

    /// A complete row of a single checked kind has the same encoding in
    /// General and Compact. Integer steps can mix kinds and widths, and
    /// even one integer folded into a prefix rules this out.
    pub(super) fn uniform_checked_kind(&self) -> Option<Kind> {
        match self.single_run()?.0 {
            Scalar::Flag => Some(Kind::Bool),
            Scalar::Single => Some(Kind::F32),
            Scalar::Double => Some(Kind::F64),
            Scalar::Integer => None,
        }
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
        if let Some((rule, width)) = self.single_run() {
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
                                && !ascii(bytes)
                                && core::str::from_utf8(bytes).is_err()
                            {
                                return Err(Error::Invalid("UTF-8"));
                            }
                        }
                        Rule::Scalar(rule) => {
                            rule.check(&mut data, step.size as usize, step.prefix as usize)?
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

impl Scalar {
    #[inline]
    fn check(self, data: &mut &[u8], width: usize, prefix: usize) -> Result<()> {
        let bad = match (self, width) {
            (Self::Integer, _) => {
                take(data, width)?;
                false
            }
            (Self::Flag, 1) => {
                if take(data, prefix + 1)?[prefix] > 1 {
                    return Err(Error::Invalid("boolean"));
                }
                false
            }
            (Self::Single, 4) => {
                !f32::from_le_bytes(*take(data, prefix + 4)?.last_chunk().unwrap()).is_finite()
            }
            (Self::Double, 8) => !double(data, prefix)?.is_finite(),
            (Self::Double, 16) => {
                !double(data, prefix)?.is_finite() || !double(data, 0)?.is_finite()
            }
            _ => {
                take(data, prefix)?;
                return self.run(data, width);
            }
        };
        if bad {
            return Err(Error::Invalid("non-finite number"));
        }
        Ok(())
    }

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

#[inline]
fn ascii(bytes: &[u8]) -> bool {
    // For short labels, overlapping first and last words cover all
    // bytes. If a high bit is present use the standard UTF-8 check.
    let n = bytes.len();
    match n {
        0 => true,
        1..=3 => (bytes[0] | bytes[n / 2] | bytes[n - 1]) < 128,
        4..=7 => {
            let a = u32::from_ne_bytes(bytes[..4].try_into().unwrap());
            let b = u32::from_ne_bytes(bytes[n - 4..].try_into().unwrap());
            (a | b) & 0x8080_8080 == 0
        }
        8..=16 => {
            let a = u64::from_ne_bytes(bytes[..8].try_into().unwrap());
            let b = u64::from_ne_bytes(bytes[n - 8..].try_into().unwrap());
            (a | b) & 0x8080_8080_8080_8080 == 0
        }
        _ => bytes.is_ascii(),
    }
}
#[inline]
fn double(data: &mut &[u8], prefix: usize) -> Result<f64> {
    Ok(f64::from_le_bytes(
        *take(data, prefix + 8)?.last_chunk().unwrap(),
    ))
}
