#![cfg(feature = "derive")]
use custom_serializer::{Error, General, Limits, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 787, version = 2)]
struct Row<'a> {
    #[field(id = 1, max_len = 12)]
    key: &'a str,
    #[field(id = 2)]
    quantity: i32,
}

#[test]
fn streaming_a_projection_matches_the_same_batch_and_error_contract() {
    let stored = [("A-04", 9), ("0001", -3), ("x", 7)];
    let project = || stored.iter().map(|&(key, quantity)| Row { key, quantity });
    let materialized = project().collect::<Vec<_>>();
    let mut buffer = vec![255; 128];
    macro_rules! check {
        ($codec:ident) => {
            let expected = $codec::encode(&materialized).unwrap();
            let frame = $codec::encode_iter(project()).unwrap();
            assert_eq!(frame, expected);
            $codec::encode_iter_into(project(), &mut buffer).unwrap();
            assert_eq!(buffer, expected);
            let limits = Limits {
                max_frame_bytes: expected.len() - 1,
                ..Limits::default()
            };
            assert_eq!(
                $codec::encode_iter_into_with_limits(project(), &mut buffer, limits),
                Err(Error::Limit("frame bytes"))
            );
            assert!(buffer.is_empty());
            $codec::encode_iter_into(project().take(0), &mut buffer).unwrap();
            assert_eq!(buffer, $codec::encode::<Row>(&[]).unwrap());
            let bad = [
                Row {
                    key: "valid",
                    quantity: 0,
                },
                Row {
                    key: "does not fit here",
                    quantity: 10,
                },
            ];
            assert!($codec::encode_iter_into(bad.into_iter(), &mut buffer).is_err());
            assert!(buffer.is_empty());
        };
    }
    check!(General);
    #[cfg(feature = "fixed")]
    {
        use custom_serializer::Fixed;
        check!(Fixed);
    }
    #[cfg(feature = "compact")]
    {
        use custom_serializer::Compact;
        check!(Compact);
    }
}

#[test]
fn narrow_scalar_batches_keep_a_small_footprint_when_prepared() {
    #[derive(Record, Debug, PartialEq, Clone)]
    #[record(id = 790, version = 3)]
    struct State {
        #[field(id = 1)]
        checked: bool,
        #[field(id = 2)]
        zone: u8,
        #[field(id = 3)]
        held: i16,
    }
    let rows = vec![
        State {
            checked: true,
            zone: 171,
            held: -35
        };
        4096
    ];
    let packet = General::encode(&rows).unwrap();
    let base = packet.len() + 4 * rows.len();
    let test = |batch: custom_serializer::PreparedBatch| {
        assert_eq!(batch.as_bytes(), packet);
        // Allow spare capacity without retaining a full machine word for
        // every one-byte flag and zone.
        assert!(
            batch.allocated_bytes() <= base + base / 4,
            "retained {} bytes for {base} bytes of frame and index",
            batch.allocated_bytes()
        );
    };
    test(General::prepare(&rows).unwrap());
    test(General::prepare_iter(rows.iter().cloned()).unwrap());
    #[cfg(feature = "bindings")]
    {
        use custom_serializer::{Template, Value};
        let schema = Template::from_bytes(&General::encode::<State>(&[]).unwrap()).unwrap();
        let dynamic = schema
            .try_prepare::<Error>(rows.len(), Limits::portable(), |i, fields| {
                fields.push(Value::Bool(rows[i].checked))?;
                fields.push(Value::U8(rows[i].zone))?;
                fields.push(Value::I16(rows[i].held))
            })
            .unwrap();
        test(dynamic);
    }
    #[cfg(feature = "delta")]
    {
        use custom_serializer::{Checkpoint, Delta};
        let changes = rows.into_iter().enumerate().collect::<Vec<_>>();
        let base = Checkpoint {
            stream: 9,
            revision: 44,
            count: changes.len(),
        };
        let mut message = Vec::new();
        Delta::encode_changes_into(base, 45, &changes, &mut message, Limits::portable()).unwrap();
        assert!(message.capacity() <= message.len() + message.len() / 4);
    }
}

#[test]
fn sparse_variable_records_pay_for_their_values_once() {
    #[derive(Record, Clone, Debug, PartialEq)]
    #[record(id = 791, version = 1)]
    struct Label<'a> {
        #[field(id = 1, max_len = 2048)]
        code: Option<&'a str>,
        #[field(id = 2)]
        attachment: Option<&'a [u8]>,
        #[field(id = 3)]
        quantity: Option<u64>,
    }

    for (code, quantity) in [(None, None), (Some(""), None), (Some("A"), Some(2))] {
        let rows = vec![
            Label {
                code,
                attachment: None,
                quantity
            };
            4096
        ];
        let frame = General::encode(&rows).unwrap();
        let minimum = frame.len() + rows.len() * 4;
        let compact = |batch: custom_serializer::PreparedBatch| {
            assert_eq!(batch.as_bytes(), frame);
            assert!(
                batch.allocated_bytes() <= minimum + minimum / 2,
                "retained {} bytes for {minimum} bytes of frame and index",
                batch.allocated_bytes()
            );
        };
        assert!(frame.capacity() <= frame.len() + frame.len() / 2);
        compact(General::prepare(&rows).unwrap());
        let mut seen = 0;
        compact(General::prepare_iter(rows.iter().cloned().inspect(|_| seen += 1)).unwrap());
        assert_eq!(seen, rows.len());
        #[cfg(feature = "bindings")]
        {
            use custom_serializer::Template;
            let schema = Template::from_bytes(&General::encode::<Label<'_>>(&[]).unwrap()).unwrap();
            seen = 0;
            compact(
                schema
                    .try_prepare::<Error>(rows.len(), Limits::portable(), |i, writer| {
                        assert_eq!(seen, i);
                        seen += 1;
                        for j in 0..3 {
                            writer.push(rows[i].field(j)?)?;
                        }
                        Ok(())
                    })
                    .unwrap(),
            );
            assert_eq!(seen, rows.len());
        }
        #[cfg(feature = "delta")]
        {
            use custom_serializer::{Checkpoint, Delta};
            let base = Checkpoint {
                stream: 91,
                revision: 7,
                count: rows.len(),
            };
            let changes = rows.iter().cloned().enumerate().collect::<Vec<_>>();
            let message = Delta::encode_changes(base, 8, &changes).unwrap();
            assert!(message.capacity() <= message.len() + message.len() / 2);
            #[cfg(feature = "bindings")]
            {
                use custom_serializer::Template;
                let schema =
                    Template::from_bytes(&General::encode::<Label<'_>>(&[]).unwrap()).unwrap();
                let mut out = Vec::new();
                schema
                    .try_encode_changes_into::<Error>(
                        base,
                        8,
                        rows.len(),
                        &mut out,
                        Limits::portable(),
                        |i, writer| {
                            for j in 0..3 {
                                writer.push(rows[i].field(j)?)?;
                            }
                            Ok(i)
                        },
                    )
                    .unwrap();
                assert_eq!(out, message);
                assert!(out.capacity() <= out.len() + out.len() / 2);
            }
        }
    }

    // Empty, dense, and uneven prefixes must have exactly the same
    // value checks even when the first estimate differs from the tail.
    let large = "ó".repeat(1000);
    for boundary in [0, 1, 31, 32, 33, 64, 189, 190, 191] {
        for prefix in [false, true] {
            let items = (0..191)
                .map(|i| Label {
                    code: ((i < boundary) == prefix).then_some(large.as_str()),
                    quantity: (i % 2 == 1).then_some(9),
                    attachment: (i % 59 == 0).then_some(&[0x00, 0xff][..]),
                })
                .collect::<Vec<_>>();
            let expected = General::encode(&items).unwrap();
            assert_eq!(General::decode::<Label<'_>>(&expected).unwrap(), items);
            let mut limits = Limits {
                max_frame_bytes: expected.len(),
                ..Limits::portable()
            };
            let mut out = Vec::with_capacity(expected.len());
            General::encode_iter_into_with_limits(items.iter().cloned(), &mut out, limits).unwrap();
            assert_eq!(out, expected);
            limits.max_frame_bytes -= 1;
            let mut seen = 0;
            let result = General::encode_iter_into_with_limits(
                items.iter().cloned().inspect(|_| seen += 1),
                &mut out,
                limits,
            );
            assert_eq!(result, Err(Error::Limit("frame bytes")));
            assert_eq!(seen, items.len());
            assert!(out.is_empty());
        }
    }
}

#[test]
fn a_bad_size_hint_never_returns_a_partial_frame() {
    struct Miscount {
        actual: usize,
        declared: usize,
    }
    impl Iterator for Miscount {
        type Item = Row<'static>;
        fn next(&mut self) -> Option<Self::Item> {
            self.actual = self.actual.checked_sub(1)?;
            Some(Row {
                key: "x",
                quantity: 42,
            })
        }
        fn size_hint(&self) -> (usize, Option<usize>) {
            (self.declared, Some(self.declared))
        }
    }
    impl ExactSizeIterator for Miscount {}
    let mut out = vec![255; 512];
    for (actual, declared) in [(2, 1), (0, 1), (1, 0)] {
        assert_eq!(
            General::encode_iter_into(Miscount { actual, declared }, &mut out),
            Err(Error::Invalid("iterator length"))
        );
        assert!(out.is_empty());
        assert!(matches!(
            General::prepare_iter(Miscount { actual, declared }),
            Err(Error::Invalid("iterator length"))
        ));
    }
}

#[test]
fn capture_a_fallible_projection_without_a_row_vector() {
    use std::cell::Cell;
    #[derive(Debug, PartialEq)]
    enum Fault {
        InvalidKey(usize),
        Wire(Error),
    }
    impl From<Error> for Fault {
        fn from(e: Error) -> Self {
            Self::Wire(e)
        }
    }
    let calls = Cell::new(0);
    let values = [("A", 2), ("Ø", 3), ("", 4)];
    let make = || {
        values.iter().map(|&(key, quantity)| {
            calls.set(calls.get() + 1);
            Row { key, quantity }
        })
    };
    macro_rules! check {
        ($codec:ident) => {{
            calls.set(0);
            let captured = $codec::prepare_iter(make()).unwrap();
            assert_eq!(calls.get(), 3);
            assert!(captured.allocated_bytes() >= captured.as_bytes().len() + 4 * captured.len());
            assert_eq!(captured.as_bytes(), $codec::encode_iter(make()).unwrap());
            let mut out = Vec::new();
            captured.copy_selected_into(&[2, 0, 2], &mut out).unwrap();
            assert_eq!(
                out,
                $codec::encode_iter(
                    [2, 0, 2]
                        .map(|i| Row {
                            key: values[i].0,
                            quantity: values[i].1
                        })
                        .into_iter()
                )
                .unwrap()
            );
            assert!($codec::prepare_iter(make().take(0)).unwrap().is_empty());
            let projected = make().map(Ok::<_, Fault>);
            let batch = $codec::try_prepare_iter(projected).unwrap();
            assert_eq!(batch.as_bytes(), captured.as_bytes());

            calls.set(0);
            let mut limits = Limits {
                max_row_storage: 11,
                ..Limits::portable()
            };
            assert!(matches!(
                $codec::prepare_iter_with_limits(make(), limits),
                Err(Error::Limit("row storage"))
            ));
            assert_eq!(calls.get(), 0);
            limits.max_row_storage = 12;
            let incomplete = make().enumerate().map(|(i, r)| {
                if i == 1 {
                    Err(Fault::InvalidKey(i))
                } else {
                    Ok(r)
                }
            });
            assert!(matches!(
                $codec::try_prepare_iter_with_limits(incomplete, limits),
                Err(Fault::InvalidKey(1))
            ));
            assert_eq!(calls.get(), 2);
            limits.max_frame_bytes = captured.as_bytes().len() - 1;
            assert!(matches!(
                $codec::try_prepare_iter_with_limits(make().map(Ok::<_, Fault>), limits),
                Err(Fault::Wire(Error::Limit("frame bytes")))
            ));
        }};
    }
    check!(General);
    #[cfg(feature = "compact")]
    {
        use custom_serializer::Compact;
        check!(Compact);
    }
}

#[test]
fn fallible_projection_keeps_domain_errors_and_stops_at_the_first_failure() {
    #[derive(Debug, PartialEq)]
    enum ProjectionError {
        OutOfRange(usize),
        Codec(Error),
    }
    impl From<Error> for ProjectionError {
        fn from(value: Error) -> Self {
            Self::Codec(value)
        }
    }
    let source = [1_i64, i64::MAX, 8];
    macro_rules! check {
        ($codec:ident) => {{
            let mut out = vec![1, 2, 3];
            let mut visited = 0;
            let projected = source.iter().enumerate().map(|(i, &n)| {
                visited += 1;
                let quantity = i32::try_from(n).map_err(|_| ProjectionError::OutOfRange(i))?;
                Ok::<_, ProjectionError>(Row {
                    key: "001",
                    quantity,
                })
            });
            assert_eq!(
                $codec::try_encode_iter_into(projected, &mut out),
                Err(ProjectionError::OutOfRange(1))
            );
            assert_eq!(visited, 2);
            assert!(out.is_empty());

            let make = || {
                [Ok::<_, ProjectionError>(Row {
                    key: "001",
                    quantity: 1,
                })]
                .into_iter()
            };
            let frame = $codec::try_encode_iter(make()).unwrap();
            assert_eq!(
                frame,
                $codec::encode(&[Row {
                    key: "001",
                    quantity: 1
                }])
                .unwrap()
            );
            let limits = Limits {
                max_rows: 0,
                ..Limits::default()
            };
            assert_eq!(
                $codec::try_encode_iter_into_with_limits(make(), &mut out, limits),
                Err(ProjectionError::Codec(Error::Limit("row count")))
            );
            assert!(out.is_empty());
        }};
    }
    check!(General);
    #[cfg(feature = "fixed")]
    {
        use custom_serializer::Fixed;
        check!(Fixed);
    }
    #[cfg(feature = "compact")]
    {
        use custom_serializer::Compact;
        check!(Compact);
    }
}
