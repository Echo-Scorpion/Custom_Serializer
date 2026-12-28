#![cfg(feature = "derive")]

use custom_serializer::{Error, General, Record, RowDirectory};

#[derive(Record, Debug, PartialEq)]
#[record(id = 910, version = 1)]
struct Item<'a> {
    #[field(id = 1, max_len = 64)]
    name: &'a str,
    #[field(id = 2)]
    count: i64,
}

fn items() -> [Item<'static>; 4] {
    [
        Item {
            name: "",
            count: -1,
        },
        Item {
            name: "shelf A",
            count: 2,
        },
        Item {
            name: "München",
            count: i64::MIN,
        },
        Item {
            name: "📦",
            count: 128,
        },
    ]
}

#[test]
fn read_only_the_selected_payload_after_dropping_the_source() {
    let rows = items();
    let prepared = General::prepare(&rows).unwrap();
    let stored = prepared.as_bytes().to_vec();
    let directory: RowDirectory<_> = prepared.into_directory(("items", 72)).unwrap();
    let header = General::encode::<Item>(&[]).unwrap().len();
    let begin = header + 4 + 8;
    let end = stored.len() - (4 + rows[3].name.len() + 8);
    assert_eq!(directory.source_range(1..3).unwrap(), begin..end);
    let mut out = Vec::new();
    directory
        .try_read_into(1..3, &mut out, |key, span| {
            assert_eq!(*key, ("items", 72));
            assert_eq!(span, begin..end);
            Ok::<_, Error>(&stored[span])
        })
        .unwrap();
    assert_eq!(out, General::encode(&rows[1..3]).unwrap());
    assert_eq!(General::decode::<Item>(&out).unwrap(), &rows[1..3]);
}

#[test]
fn retain_metadata_from_a_borrowed_index_and_read_every_page() {
    macro_rules! check {
        ($codec:ty) => {{
            let rows = items();
            let stored = <$codec>::encode(&rows).unwrap();
            let directory = {
                let scratch = stored.clone();
                let index = <$codec>::index::<Item>(&scratch).unwrap();
                index.view().directory(String::from("pinned")).unwrap()
            };
            assert_eq!(directory.source(), "pinned");
            assert_eq!(directory.len(), rows.len());
            assert!(!directory.is_empty());
            let header = <$codec>::encode::<Item>(&[]).unwrap().len();
            assert_eq!(directory.allocated_bytes(), header + rows.len() * 4);
            let mut out = Vec::with_capacity(stored.len());
            let initial = out.as_ptr();
            for start in 0..=rows.len() {
                for end in start..=rows.len() {
                    let mut reads = 0;
                    let begin = <$codec>::encode(&rows[..start]).unwrap().len();
                    let until = <$codec>::encode(&rows[..end]).unwrap().len();
                    directory
                        .try_read_into(start..end, &mut out, |key, span| {
                            reads += 1;
                            assert_eq!(key, "pinned");
                            assert_eq!(span, begin..until);
                            Ok::<_, Error>(stored[span].to_vec())
                        })
                        .unwrap();
                    assert_eq!(reads, 1);
                    assert_eq!(out, <$codec>::encode(&rows[start..end]).unwrap());
                    assert_eq!(out.as_ptr(), initial);
                    out.resize(stored.len(), 0xA5);
                    directory
                        .try_fill_into(start..end, &mut out, |key, span, dest| {
                            reads += 1;
                            assert_eq!(key, "pinned");
                            assert_eq!(span, begin..until);
                            assert_eq!(dest.len(), span.len());
                            assert!(dest.iter().all(|b| *b == 0));
                            assert_eq!(dest.as_ptr(), initial.wrapping_add(header));
                            dest.copy_from_slice(&stored[span]);
                            Ok::<_, Error>(dest.len())
                        })
                        .unwrap();
                    assert_eq!(reads, 2);
                    assert_eq!(out, <$codec>::encode(&rows[start..end]).unwrap());
                    assert_eq!(out.as_ptr(), initial);
                }
            }
            let empty = <$codec>::prepare::<Item>(&[])
                .unwrap()
                .into_directory(())
                .unwrap();
            assert!(empty.is_empty());
            assert_eq!(empty.source_range(0..0).unwrap(), header..header);
        }};
    }
    check!(General);
    #[cfg(feature = "compact")]
    check!(custom_serializer::Compact);
}

#[derive(Debug, PartialEq)]
enum ReadError {
    Denied,
    Codec(Error),
}

impl From<Error> for ReadError {
    fn from(error: Error) -> Self {
        Self::Codec(error)
    }
}

#[test]
fn reject_bad_ranges_and_never_leave_a_stale_page_after_a_failed_read() {
    let rows = items();
    let batch = General::prepare(&rows).unwrap();
    let stored = batch.as_bytes().to_vec();
    let directory = batch.into_directory(90).unwrap();
    let mut out = stored.clone();
    let reverse = std::ops::Range { start: 2, end: 1 };
    for page in [reverse, 2..5, 5..5, 0..usize::MAX] {
        let error = directory.source_range(page.clone()).unwrap_err();
        assert_eq!(error, Error::Invalid("row range"));
        let actual = directory.try_read_into(page, &mut out, |_, _| -> Result<&[u8], ReadError> {
            panic!("invalid ranges must not reach storage")
        });
        assert_eq!(actual, Err(ReadError::Codec(error)));
        assert!(out.is_empty());
        out.extend_from_slice(&stored);
    }

    for page in [1..3, 0..0, 4..4] {
        let denied = directory.try_read_into(page.clone(), &mut out, |key, _| {
            assert_eq!(*key, 90);
            Err::<Vec<u8>, _>(ReadError::Denied)
        });
        assert_eq!(denied, Err(ReadError::Denied));
        assert!(out.is_empty());
        out.extend_from_slice(&stored);
        let long = directory.try_read_into(page, &mut out, |_, span| {
            Ok::<_, ReadError>(vec![0; span.len() + 1])
        });
        assert_eq!(
            long,
            Err(ReadError::Codec(Error::Invalid("fetched byte count")))
        );
        assert!(out.is_empty());
    }
    let short = directory.try_read_into(1..2, &mut out, |_, _| Ok::<_, Error>([]));
    assert_eq!(short, Err(Error::Invalid("fetched byte count")));
    assert!(out.is_empty());

    out.extend_from_slice(&stored);
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        directory.try_read_into(0..4, &mut out, |_, _| -> Result<Vec<u8>, Error> {
            panic!("interrupted read")
        })
    }));
    assert!(interrupted.is_err());
    assert!(out.is_empty());
    directory
        .try_read_into(0..4, &mut out, |_, span| Ok::<_, Error>(&stored[span]))
        .unwrap();
    assert_eq!(out, stored);
}

#[test]
fn filling_an_exact_destination_stops_before_io_or_discards_any_partial_result() {
    let rows = items();
    let stored = General::encode(&rows).unwrap();
    let directory = General::prepare(&rows).unwrap().into_directory(42).unwrap();
    let mut out = stored.clone();
    let invalid = directory.try_fill_into(0..usize::MAX, &mut out, |_, _, _| -> Result<_, Error> {
        panic!("invalid ranges must not reach storage")
    });
    assert_eq!(invalid, Err(Error::Invalid("row range")));
    assert!(out.is_empty());

    for reported in [0, 1, usize::MAX] {
        out.extend_from_slice(&stored);
        let short = directory.try_fill_into(0..1, &mut out, |_, _, dest| {
            dest[0] = 7;
            Ok::<_, Error>(reported)
        });
        assert_eq!(short, Err(Error::Invalid("fetched byte count")));
        assert!(out.is_empty());
    }
    for rows in [0..0, 2..4, 4..4] {
        out.extend_from_slice(&stored);
        let denied = directory.try_fill_into(rows, &mut out, |_, _, dest| {
            dest.fill(7);
            Err(ReadError::Denied)
        });
        assert_eq!(denied, Err(ReadError::Denied));
        assert!(out.is_empty());
    }
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        directory.try_fill_into(0..4, &mut out, |_, _, dest| -> Result<_, Error> {
            dest[0] = 13;
            panic!("interrupted")
        })
    }));
    assert!(interrupted.is_err());
    assert!(out.is_empty());
    directory
        .try_fill_into(0..4, &mut out, |_, span, dest| {
            assert!(dest.iter().all(|b| *b == 0));
            dest.copy_from_slice(&stored[span]);
            Ok::<_, Error>(dest.len())
        })
        .unwrap();
    assert_eq!(out, stored);
}

#[cfg(feature = "delta")]
#[test]
fn apply_snapshot_limits_before_fetching_and_keep_offsets_relative_to_the_frame() {
    use custom_serializer::Limits;

    let rows = items();
    let stored = General::encode(&rows).unwrap();
    let directory = General::prepare_with_limits(
        &rows,
        Limits {
            max_frame_bytes: stored.len() + 19,
            ..Limits::default()
        },
    )
    .unwrap()
    .into_directory(9)
    .unwrap();
    let mut out = stored.clone();
    let rejected =
        directory.try_read_snapshot_into(7, 801, 0..4, &mut out, |_, _| -> Result<&[u8], Error> {
            panic!("check the complete envelope before reading")
        });
    assert_eq!(rejected, Err(Error::Limit("frame bytes")));
    assert!(out.is_empty());

    let rejected =
        directory.try_fill_snapshot_into(7, 801, 0..4, &mut out, |_, _, _| -> Result<_, Error> {
            panic!("check the complete envelope before filling")
        });
    assert_eq!(rejected, Err(Error::Limit("frame bytes")));
    assert!(out.is_empty());

    let index = General::index::<Item>(&stored).unwrap();
    for page in [0..0, 1..3, 3..4] {
        let mut expected = Vec::new();
        index
            .select_range(page.clone())
            .unwrap()
            .snapshot(7, 802)
            .unwrap()
            .write_into(&mut expected)
            .unwrap();
        directory
            .try_read_snapshot_into(7, 802, page.clone(), &mut out, |_, span| {
                assert_eq!(span, directory.source_range(page.clone()).unwrap());
                Ok::<_, Error>(&stored[span])
            })
            .unwrap();
        assert_eq!(out, expected);
        directory
            .try_fill_snapshot_into(7, 802, page.clone(), &mut out, |key, span, dest| {
                assert_eq!(*key, 9);
                assert_eq!(span, directory.source_range(page).unwrap());
                dest.copy_from_slice(&stored[span]);
                Ok::<_, Error>(dest.len())
            })
            .unwrap();
        assert_eq!(out, expected);
    }
}
