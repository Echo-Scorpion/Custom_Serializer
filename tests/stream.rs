#![cfg(feature = "derive")]

use custom_serializer::{rows_with_limits, Layout, Limits, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 204, version = 1)]
struct Line<'a> {
    #[field(id = 1, max_len = 12)]
    label: &'a str,
    #[field(id = 2)]
    ready: bool,
}

fn layouts() -> impl Iterator<Item = Layout> {
    [
        Layout::General,
        Layout::Fixed,
        Layout::Compact,
        Layout::Columnar,
    ]
    .into_iter()
    .filter(|layout| layout.enabled())
}

#[test]
fn scan_borrows_each_row_with_only_one_record_of_storage() {
    let expected = [
        Line {
            label: "A",
            ready: true,
        },
        Line {
            label: "β-2",
            ready: false,
        },
        Line {
            label: "",
            ready: true,
        },
    ];
    for layout in layouts() {
        let frame = layout.encode(&expected).unwrap();
        let limits = Limits {
            max_row_storage: size_of::<Line>(),
            ..Limits::default()
        };
        assert!(custom_serializer::decode_with_limits::<Line>(&frame, limits).is_err());
        let mut scan = rows_with_limits::<Line>(&frame, limits).unwrap();
        for line in &expected {
            let row = scan.next().unwrap().unwrap();
            assert_eq!(&row, line);
            if !row.label.is_empty() {
                assert!(frame.as_ptr_range().contains(&row.label.as_ptr()));
            }
        }
        assert!(scan.next().is_none());
        scan.finish().unwrap();
    }
}

#[test]
fn a_corrupt_second_record_ends_the_scan_and_finish_preserves_the_error() {
    let expected = [
        Line {
            label: "a",
            ready: true,
        },
        Line {
            label: "b",
            ready: false,
        },
        Line {
            label: "c",
            ready: true,
        },
    ];
    for layout in layouts() {
        let mut frame = layout.encode(&expected).unwrap();
        let boolean = match layout {
            Layout::Columnar => frame.len() - 2,
            _ => 48 + 2 * (frame.len() - 48) / 3 - 1,
        };
        frame[boolean] = 3;
        let mut scan = custom_serializer::rows::<Line>(&frame).unwrap();
        assert_eq!(scan.next().unwrap().unwrap(), expected[0]);
        let error = scan.next().unwrap().unwrap_err();
        assert!(scan.next().is_none());
        assert_eq!(scan.finish(), Err(error.clone()));
        assert_eq!(
            custom_serializer::rows::<Line>(&frame).unwrap().finish(),
            Err(error)
        );
    }
}

#[test]
fn an_extra_payload_byte_is_never_hidden_by_an_empty_or_completed_scan() {
    let records = [Line {
        label: "s",
        ready: true,
    }];
    for layout in layouts() {
        for count in 0..=1 {
            let mut frame = layout.encode(&records[..count]).unwrap();
            frame.push(0);
            let len = frame.len() - 48;
            frame[20..24].copy_from_slice(&(len as u32).to_le_bytes());
            if layout == Layout::Columnar {
                // Grow the text column, keeping a complete boolean column.
                let end = (len - 12) as u32;
                frame[52..56].copy_from_slice(&(end - count as u32).to_le_bytes());
                frame[56..60].copy_from_slice(&end.to_le_bytes());
            }
            assert!(custom_serializer::decode::<Line>(&frame).is_err());
            let result = custom_serializer::rows::<Line>(&frame)
                .and_then(|scan| scan.collect::<custom_serializer::Result<Vec<_>>>());
            assert!(
                result.is_err(),
                "{layout:?} accepted {count} with an extra byte"
            );
        }
    }
}

#[test]
fn read_concatenated_frames_even_if_the_source_returns_one_byte_at_a_time() {
    use std::io::{self, Read};
    struct Bytewise<'a>(&'a [u8]);
    impl Read for Bytewise<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let n = out.len().min(1);
            self.0.read(&mut out[..n])
        }
    }
    let expected = [Line {
        label: "077",
        ready: false,
    }];
    let input: Vec<u8> = layouts()
        .flat_map(|format| format.encode(&expected).unwrap())
        .collect();
    let source = Bytewise(&input);
    let mut stream = custom_serializer::FrameReader::new(source);
    for _ in layouts() {
        let scan = stream.next_rows::<Line>().unwrap().unwrap();
        let rows = scan.collect::<custom_serializer::Result<Vec<_>>>().unwrap();
        assert_eq!(rows, expected);
    }
    assert!(stream.next_rows::<Line>().unwrap().is_none());
}

#[test]
fn reject_invalid_framing_before_reading_the_body_and_never_guess_the_next_header() {
    use custom_serializer::FrameReader;
    use std::io::{Cursor, ErrorKind};
    let good = Layout::General
        .encode(&[Line {
            label: "abc",
            ready: true,
        }])
        .unwrap();
    for limit in [
        Limits {
            max_frame_bytes: good.len() - 1,
            ..Limits::default()
        },
        Limits {
            max_rows: 0,
            ..Limits::default()
        },
        Limits {
            max_fields: 1,
            ..Limits::default()
        },
        Limits {
            max_cells: 1,
            ..Limits::default()
        },
    ] {
        let mut source = Cursor::new(good.clone());
        let mut stream = FrameReader::with_limits(&mut source, limit);
        assert_eq!(
            stream.next_frame().unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(source.position(), 24);
    }
    for cut in 1..good.len() {
        let mut stream = FrameReader::new(&good[..cut]);
        assert_eq!(
            stream.next_frame().unwrap_err().kind(),
            ErrorKind::UnexpectedEof
        );
        assert!(stream.next_frame().is_err());
    }
    let garbage = [[0; 24].as_slice(), &good].concat();
    let mut stream = FrameReader::new(&garbage[..]);
    assert!(stream.next_frame().is_err());
    assert!(stream.next_frame().is_err());
}

#[test]
fn typed_read_enforces_value_limits_without_losing_the_next_complete_frame() {
    let first = Layout::General
        .encode(&[Line {
            label: "abc",
            ready: true,
        }])
        .unwrap();
    let second = Layout::General
        .encode(&[Line {
            label: "ab",
            ready: true,
        }])
        .unwrap();
    let input = [first, second].concat();
    let mut stream = custom_serializer::FrameReader::with_limits(
        input.as_slice(),
        Limits {
            max_value_bytes: 2,
            ..Limits::default()
        },
    );
    let scan = stream.next_rows::<Line>().unwrap().unwrap();
    assert_eq!(
        scan.finish(),
        Err(custom_serializer::Error::Limit("value bytes"))
    );
    let row = stream
        .next_rows::<Line>()
        .unwrap()
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(row.label, "ab");
}
