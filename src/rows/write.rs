//! Synchronous scatter/gather output for a preflighted page.
use super::RowSelection;
use std::io::{self, ErrorKind, IoSlice, Write};

// Keep the descriptor list on the stack and accept heavily fragmented
// selections without building an unbounded vector of slices.
const WINDOW: usize = 16;

impl RowSelection<'_> {
    /// Append the complete selected frame or snapshot to a blocking writer.
    ///
    /// This writes borrowed segments in groups of at most 16, without
    /// allocating a page. It handles short writes and retries interruptions.
    /// It neither flushes nor closes the writer. If the writer only handles
    /// one slice at a time, a buffered writer may reduce system calls.
    ///
    /// An error (including `WouldBlock`) can leave a prefix at the destination.
    /// Discard or repair that partial message before starting again. The
    /// selection stays usable. For resumable I/O, track progress in
    /// [`Self::segments`] instead.
    pub fn write_to<W: Write + ?Sized>(&self, writer: &mut W) -> io::Result<()> {
        let mut parts = self.segments().filter(|part| !part.bytes.is_empty());
        let mut slots = [IoSlice::new(&[]); WINDOW];
        loop {
            let mut bytes = 0;
            let mut used = 0;
            for (slot, part) in slots.iter_mut().zip(&mut parts) {
                *slot = IoSlice::new(part.bytes);
                bytes += part.bytes.len();
                used += 1;
            }
            drain(writer, &mut slots[..used], bytes)?;
            if used < WINDOW {
                return Ok(());
            }
        }
    }
}

fn drain<W: Write + ?Sized>(
    writer: &mut W,
    mut parts: &mut [IoSlice<'_>],
    mut left: usize,
) -> io::Result<()> {
    while left > 0 {
        match writer.write_vectored(parts) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) if n > left => return Err(ErrorKind::InvalidData.into()),
            Ok(n) => {
                left -= n;
                IoSlice::advance_slices(&mut parts, n);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
