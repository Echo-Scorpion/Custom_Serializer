//! Walk one nonempty, length-prefixed sequence of the generated borrowed rows.
//! Counts come from the fixture. Never allocate based on a wire count.
use crate::shared::Item;

pub(super) fn walk<'a>(
    input: &'a [u8],
    expected: usize,
    mut visit: impl FnMut(u32, &Item<'a>),
) -> Result<(u32, Item<'a>), &'static str> {
    let (count, mut tail) =
        postcard::take_from_bytes::<usize>(input).map_err(|_| "missing row count")?;
    if count == 0 || count != expected || input.len() > u32::MAX as usize {
        return Err("unexpected batch size");
    }
    let start = (input.len() - tail.len()) as u32;
    let mut next = || -> Result<Item<'a>, &'static str> {
        let (row, rest) = postcard::take_from_bytes::<Item>(tail).map_err(|_| "invalid row")?;
        visit((input.len() - rest.len()) as u32, &row);
        tail = rest;
        Ok(row)
    };
    for _ in 1..count {
        next()?;
    }
    let last = next()?;
    if !tail.is_empty() {
        return Err("trailing bytes");
    }
    Ok((start, last))
}
