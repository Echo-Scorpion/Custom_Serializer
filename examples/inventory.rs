//! Export one synthetic record, relay bounded packets, or independently
//! validate a captured series of updates outside the timed transport.
use custom_serializer::{Bindings, Layout, Limits, Presence, Record, Snapshot};
use std::error::Error;
use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

#[derive(Record)]
#[record(id = 503, version = 1)]
struct Stock<'a> {
    #[field(id = 1, max_len = 12)]
    sku: &'a str,
    #[field(id = 2, max_len = 72)]
    description: &'a str,
    #[field(id = 3, max_len = 12)]
    bin: &'a str,
    #[field(id = 4, max_len = 20)]
    family: &'a str,
    #[field(id = 5)]
    on_hand: u32,
    #[field(id = 6)]
    allocated: u32,
    #[field(id = 7)]
    incoming: u32,
    #[field(id = 8, tag = 100)]
    unit_cents: u32,
    #[field(id = 9)]
    lead_days: u16,
    #[field(id = 10)]
    reorder_at: u32,
    #[field(id = 11)]
    active: bool,
    #[field(id = 12)]
    counted_day: Option<u32>,
    #[field(id = 13, max_len = 48)]
    note: Presence<&'a str>,
}

#[derive(Record)]
#[record(id = 504, version = 1)]
struct Lookup<'a> {
    #[field(id = 1, max_len = 12)]
    sku: &'a str,
}

const MAX_MESSAGE: usize = 1 << 20;

fn verify() -> Result<(), Box<dyn Error>> {
    // Keep the captured bytes alive for all borrowed replacement records.
    let mut data = Vec::new();
    io::stdin()
        .take((MAX_MESSAGE + 1) as u64)
        .read_to_end(&mut data)?;
    if data.len() > MAX_MESSAGE {
        return Err("capture too large".into());
    }
    let mut rest = data.as_slice();
    let mut next = || -> io::Result<Option<&[u8]>> {
        if rest.is_empty() {
            return Ok(None);
        }
        let mut size = [0; 4];
        rest.read_exact(&mut size)?;
        let (frame, tail) = rest
            .split_at_checked(u32::from_le_bytes(size) as usize)
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        rest = tail;
        Ok(Some(frame))
    };
    let limits = Limits {
        max_rows: 200,
        ..Limits::portable()
    };
    let mut current =
        Snapshot::<Stock>::decode_with_limits(741, next()?.ok_or("empty capture")?, limits)?;
    let mut spare = Vec::new();
    while let Some(update) = next()? {
        current.refresh_reusing(update, &mut spare, limits)?;
    }
    io::stdout().write_all(&current.encode(Layout::General)?)?;
    Ok(())
}

fn transfer(mut sender: impl Write, mut receiver: impl Read) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::BufWriter::new(io::stdout().lock());
    let mut request = [0; 8];
    let mut header = [0; 20];
    let mut data = Vec::new();
    loop {
        let n = input.read(&mut request)?;
        if n == 0 {
            return Ok(());
        }
        input.read_exact(&mut request[n..])?;
        let start = Instant::now();
        sender.write_all(&request)?;
        sender.flush()?;
        receiver.read_exact(&mut header)?;
        let size = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        if size > MAX_MESSAGE {
            return Err(io::ErrorKind::InvalidData.into());
        }
        data.resize(size, 0);
        receiver.read_exact(&mut data)?;
        let elapsed = start.elapsed().as_nanos() as u64;
        output.write_all(&header)?;
        output.write_all(&elapsed.to_le_bytes())?;
        output.write_all(&data)?;
        output.flush()?;
    }
}

fn relay(python: std::ffi::OsString) -> Result<(), Box<dyn Error>> {
    // Both JSON and binary take the exact same persistently open pipes.
    let mut producer = Command::new(python);
    if std::env::var_os("PILOT_EXTRA_JSON").is_none() {
        // Use only the staged client unless the two optional JSON packages
        // have explicitly been requested from the benchmark environment.
        producer.arg("-S");
    }
    let mut child = producer
        .args(["-B", "-u", "producer.py"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let result = transfer(child.stdin.take().unwrap(), child.stdout.take().unwrap());
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    if !status.success() {
        return Err("producer failed".into());
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    match args.next().and_then(|v| v.into_string().ok()).as_deref() {
        Some("python") => print!("{}", Bindings::for_record::<Stock>()?.python),
        Some("typescript") => print!("{}", Bindings::for_record::<Stock>()?.typescript),
        Some("key-python") => print!("{}", Bindings::for_record::<Lookup>()?.python),
        Some("key-typescript") => print!("{}", Bindings::for_record::<Lookup>()?.typescript),
        Some("relay") => return relay(args.next().ok_or("expected Python executable")?),
        Some("verify") => return verify(),
        _ => {
            return Err(
                "expected python, typescript, key-python, key-typescript, relay or verify".into(),
            )
        }
    }
    Ok(())
}
