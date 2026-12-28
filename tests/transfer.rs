#![cfg(feature = "derive")]

use custom_serializer::{General, Record, RowSelection};
use std::io::{self, ErrorKind, IoSlice, Read, Write};

#[derive(Debug, Clone, Copy, Record, PartialEq)]
#[record(id = 948, version = 1)]
struct Row<'a> {
    #[field(id = 1)]
    code: u64,
    #[field(id = 2, max_len = 128)]
    label: Option<&'a str>,
}

fn fixture() -> Vec<Row<'static>> {
    (0..77)
        .map(|i| Row {
            code: u64::MAX - i,
            label: [None, Some(""), Some("Δ⚙"), Some("Aluminum bracket")][i as usize % 4],
        })
        .collect()
}

#[derive(Default)]
struct Short {
    bytes: Vec<u8>,
    attempts: usize,
    max_slices: usize,
    limit: usize,
    stop: Option<(usize, ErrorKind)>,
}

impl Write for Short {
    fn flush(&mut self) -> io::Result<()> {
        panic!("the caller owns the flush policy")
    }

    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.write_vectored(&[IoSlice::new(data)])
    }

    fn write_vectored(&mut self, bufs: &[IoSlice<'_>]) -> io::Result<usize> {
        assert!(!bufs.is_empty());
        assert!(bufs.iter().all(|p| !p.is_empty()));
        self.attempts += 1;
        self.max_slices = self.max_slices.max(bufs.len());
        if self.attempts % 3 == 1 {
            return Err(ErrorKind::Interrupted.into());
        }
        let mut left = self.limit;
        if let Some((at, error)) = self.stop {
            if self.bytes.len() == at {
                return if error == ErrorKind::WriteZero {
                    Ok(0)
                } else {
                    Err(error.into())
                };
            }
            left = left.min(at - self.bytes.len());
        }
        let initial = left;
        for part in bufs {
            let count = left.min(part.len());
            self.bytes.extend_from_slice(&part[..count]);
            left -= count;
            if left == 0 {
                break;
            }
        }
        Ok(initial - left)
    }
}

fn compare(page: &RowSelection<'_>, expected: &[u8]) {
    assert_eq!(page.byte_len(), expected.len());
    for limit in [1, 7, 17, 137, usize::MAX] {
        let mut output = Short {
            limit,
            ..Short::default()
        };
        page.write_to(&mut output as &mut dyn Write).unwrap();
        assert_eq!(output.bytes, expected);
        assert!(output.max_slices <= 16);
    }
}

#[test]
fn short_and_interrupted_writes_preserve_authorized_rows_and_snapshot_prefixes() {
    let rows = fixture();
    let general = General::prepare(&rows).unwrap();
    #[cfg(feature = "compact")]
    let compact = custom_serializer::Compact::prepare(&rows).unwrap();
    let scatter: Vec<_> = (0..512).map(|i| (i * 7 + 3) % rows.len()).collect();
    for order in [&[][..], &[17, 17, 0], &[4, 5, 6], &scatter] {
        let selected: Vec<_> = order.iter().map(|&i| rows[i]).collect();
        compare(
            &general.select(order).unwrap(),
            &General::encode(&selected).unwrap(),
        );
        #[cfg(feature = "compact")]
        compare(
            &compact.select(order).unwrap(),
            &custom_serializer::Compact::encode(&selected).unwrap(),
        );
        #[cfg(feature = "delta")]
        {
            use custom_serializer::{Layout, Snapshot};
            let reference = Snapshot::new(317, u64::MAX, selected);
            compare(
                &general
                    .select(order)
                    .unwrap()
                    .snapshot(317, u64::MAX)
                    .unwrap(),
                &reference.encode(Layout::General).unwrap(),
            );
            #[cfg(feature = "compact")]
            compare(
                &compact
                    .select(order)
                    .unwrap()
                    .snapshot(317, u64::MAX)
                    .unwrap(),
                &reference.encode(Layout::Compact).unwrap(),
            );
        }
    }
    let mut output = Short {
        limit: usize::MAX,
        ..Short::default()
    };
    general
        .select(&scatter)
        .unwrap()
        .write_to(&mut output)
        .unwrap();
    assert!(output.max_slices > 1 && output.max_slices <= 16);
}

struct Single(Vec<u8>);

impl Write for Single {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let count = data.len().min(3);
        self.0.extend_from_slice(&data[..count]);
        Ok(count)
    }
    fn flush(&mut self) -> io::Result<()> {
        unreachable!()
    }
}

#[test]
fn scalar_only_sinks_and_rejected_writes_leave_the_index_reusable() {
    let rows = fixture();
    let frame = General::encode(&rows).unwrap();
    let relay = General::index::<Row>(&frame).unwrap();
    let expected = General::encode(&rows[11..]).unwrap();
    let page = relay.select_range(11..rows.len()).unwrap();
    for kind in [
        ErrorKind::WriteZero,
        ErrorKind::WouldBlock,
        ErrorKind::BrokenPipe,
    ] {
        for at in [0, 17, 47, expected.len() - 1] {
            let mut sink = Short {
                limit: 19,
                stop: Some((at, kind)),
                ..Short::default()
            };
            assert_eq!(page.write_to(&mut sink).unwrap_err().kind(), kind);
            assert_eq!(sink.bytes, expected[..at]);
        }
    }
    let mut sink = Single(vec![11, 21]);
    page.write_to(&mut sink).unwrap();
    assert_eq!(&sink.0[..2], &[11, 21]);
    assert_eq!(&sink.0[2..], expected);
}

#[test]
fn loopback_delivers_the_selected_frame() -> io::Result<()> {
    use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
    use std::time::Duration;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let timeout = Duration::from_secs(5);
    let mut sender = TcpStream::connect_timeout(&listener.local_addr()?, timeout)?;
    let (mut reader, _) = listener.accept()?;
    sender.set_write_timeout(Some(timeout))?;
    reader.set_read_timeout(Some(timeout))?;
    let lines = fixture();
    let batch = General::prepare(&lines).unwrap();
    let ids: Vec<_> = (0..lines.len()).rev().chain([5, 5]).collect();
    batch.select(&ids).unwrap().write_to(&mut sender)?;
    sender.shutdown(Shutdown::Write)?;
    let mut result = vec![];
    reader.read_to_end(&mut result)?;
    let expected: Vec<_> = ids.iter().map(|&i| lines[i]).collect();
    assert_eq!(result, General::encode(&expected).unwrap());
    assert_eq!(General::decode::<Row>(&result).unwrap(), expected);
    Ok(())
}

#[test]
fn an_invalid_byte_count_cannot_advance_beyond_the_supplied_buffers() {
    struct Invalid;
    impl Write for Invalid {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Ok(usize::MAX)
        }
        fn flush(&mut self) -> io::Result<()> {
            unreachable!()
        }
    }
    let batch = General::prepare(&fixture()).unwrap();
    let empty = batch.select(&[]).unwrap();
    assert_eq!(
        empty.write_to(&mut Invalid).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
}
