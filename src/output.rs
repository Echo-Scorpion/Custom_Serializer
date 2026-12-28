//! Output belongs to the caller. Keep initialized space for complete
//! overwrites, and make every failed replacement leave an empty buffer.
use crate::{layout::GENERAL, Limits};

pub(crate) fn replace<E>(
    out: &mut Vec<u8>,
    write: impl FnOnce(&mut Vec<u8>) -> Result<(), E>,
) -> Result<(), E> {
    // A user-supplied projection, visitor or adapter can unwind. An
    // interrupted mixture of the old and new message must never survive.
    struct Guard<'a> {
        bytes: &'a mut Vec<u8>,
        complete: bool,
    }
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            if !self.complete {
                self.bytes.clear();
            }
        }
    }

    let mut guard = Guard {
        bytes: out,
        complete: false,
    };
    write(guard.bytes)?;
    guard.complete = true;
    Ok(())
}

#[inline]
pub(crate) fn initialize<const L: u8>(
    out: &mut Vec<u8>,
    initial: usize,
    limits: Limits,
) -> crate::Result<()> {
    limits.frame(initial)?;
    if L == GENERAL {
        // Each General field overwrites its complete slot. The growth
        // check uses the initialized length, so cap even a reused buffer.
        out.truncate(limits.max_frame_bytes);
    } else {
        // Other layouts can depend on fresh padding or directory bytes.
        out.clear();
    }
    if initial > out.len() {
        out.try_reserve(initial - out.len())?;
        out.resize(initial, 0);
    }
    Ok(())
}
