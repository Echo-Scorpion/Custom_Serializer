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
