use crate::{rows_with_limits, wire::HEADER, Error, Layout, Limits, Record, Rows};
use std::io::{self, ErrorKind, Read};

/// Read concatenated CSF1 frames from a blocking source. The input buffer is
/// reused once all rows borrowing it have been released. Set timeouts on the
/// underlying transport. This reader does not attempt to resynchronize.
pub struct FrameReader<T> {
    input: T,
    limits: Limits,
    buffer: Vec<u8>,
    failed: bool,
}

fn invalid(error: Error) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, error)
}

impl<T: Read> FrameReader<T> {
    /// Start with the library's standard limits.
    pub fn new(input: T) -> Self {
        Self::with_limits(input, Limits::default())
    }

    /// Apply the supplied limits independently to each frame.
    pub fn with_limits(input: T, limits: Limits) -> Self {
        Self {
            input,
            limits,
            buffer: Vec::new(),
            failed: false,
        }
    }

    /// Read exactly one frame and start a checked scan. Clean EOF before a
    /// header returns `None`. Check the returned iterator for content errors.
    pub fn next_rows<'a, R: Record<'a>>(&'a mut self) -> io::Result<Option<Rows<'a, R>>> {
        let limits = self.limits;
        self.next_frame()?
            .map(|frame| rows_with_limits(frame, limits).map_err(invalid))
            .transpose()
    }

    /// Read one complete frame without interpreting its field descriptors or
    /// values. Use a typed decoder to validate those before accepting records.
    /// An I/O or framing failure is terminal. A typed content error after
    /// the full frame has arrived leaves the next frame accessible.
    pub fn next_frame(&mut self) -> io::Result<Option<&[u8]>> {
        if self.failed {
            return Err(invalid(Error::Invalid("stream after framing error")));
        }
        self.failed = true;
        let mut header = [0; HEADER];
        loop {
            match self.input.read(&mut header) {
                Ok(0) => {
                    self.failed = false;
                    return Ok(None);
                }
                Ok(n) => {
                    self.input.read_exact(&mut header[n..])?;
                    break;
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
        Layout::peek(&header).map_err(invalid)?;
        if header[5] != 0 {
            return Err(invalid(Error::Invalid("flags")));
        }
        let fields = u16::from_le_bytes(header[6..8].try_into().unwrap()) as usize;
        let rows = u32::from_le_bytes(header[16..20].try_into().unwrap()) as usize;
        self.limits.check(rows, fields).map_err(invalid)?;
        let payload = u32::from_le_bytes(header[20..24].try_into().unwrap()) as usize;
        let len = (HEADER + 12 * fields)
            .checked_add(payload)
            .ok_or_else(|| invalid(Error::Capacity))?;
        self.limits.frame(len).map_err(invalid)?;
        self.buffer.clear();
        self.buffer
            .try_reserve_exact(len)
            .map_err(|_| invalid(Error::Capacity))?;
        self.buffer.extend_from_slice(&header);
        self.buffer.resize(len, 0);
        self.input.read_exact(&mut self.buffer[HEADER..])?;
        self.failed = false;
        Ok(Some(&self.buffer))
    }
}
