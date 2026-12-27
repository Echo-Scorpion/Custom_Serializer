#![cfg(feature = "derive")]
use custom_serializer::{decode, Error, Layout, Limits, Presence, Record};

#[derive(Record, PartialEq, Debug)]
#[record(id = 101, version = 3)]
struct Example<'a> {
    #[field(id = 5)]
    count: i16,
    #[field(id = 2, max_len = 20)]
    key: &'a str,
    #[field(id = 3)]
    switch: Presence<bool>,
    #[field(id = 9, max_len = 15)]
    data: Option<&'a [u8]>,
    #[field(id = 10)]
    value: f32,
}
fn layouts() -> impl Iterator<Item = Layout> {
    [
        Layout::General,
        Layout::Fixed,
        Layout::Columnar,
        Layout::Compact,
    ]
    .into_iter()
    .filter(|l| l.enabled())
}
fn sample() -> [Example<'static>; 2] {
    [
        Example {
            count: -123,
            key: "A\0💡",
            switch: Presence::Value(false),
            data: Some(&[255, 0]),
            value: 1.5,
        },
        Example {
            count: i16::MAX,
            key: "Ø",
            switch: Presence::Missing,
            data: None,
            value: -0.0,
        },
    ]
}
#[test]
fn every_accepted_mutation_has_the_same_canonical_encoding() {
    for format in layouts() {
        let mut buf = format.encode(&sample()).unwrap();
        for i in 0..buf.len() {
            assert!(decode::<Example>(&buf[..i]).is_err());
            let old = buf[i];
            for b in [0, 1, 2, 3, 19, 127, 128, 132, 192, 255] {
                buf[i] = b;
                if let Ok(decoded) = decode::<Example>(&buf) {
                    let layout = Layout::peek(&buf).unwrap();
                    assert_eq!(
                        layout.encode(&decoded).unwrap(),
                        buf,
                        "{format:?} byte {i} value {b}"
                    );
                }
                #[cfg(feature = "columnar")]
                if format == Layout::Columnar {
                    assert_eq!(
                        custom_serializer::Columnar::view::<Example>(&buf).is_ok(),
                        custom_serializer::Columnar::decode::<Example>(&buf).is_ok()
                    );
                }
            }
            buf[i] = old;
        }
        buf.push(0);
        assert!(decode::<Example>(&buf).is_err());
    }
}

#[test]
fn every_limit_applies_before_returning_records() {
    for format in layouts() {
        let rows = sample();
        let buf = format.encode(&rows).unwrap();
        let limits = Limits::default();
        for restrictive in [
            Limits {
                max_frame_bytes: buf.len() - 1,
                ..limits
            },
            Limits {
                max_rows: 1,
                ..limits
            },
            Limits {
                max_fields: 4,
                ..limits
            },
            Limits {
                max_cells: 9,
                ..limits
            },
            Limits {
                max_value_bytes: 4,
                ..limits
            },
            Limits {
                max_row_storage: 1,
                ..limits
            },
        ] {
            assert!(matches!(
                custom_serializer::decode_with_limits::<Example>(&buf, restrictive),
                Err(Error::Limit(_))
            ));
        }
    }
}

#[test]
fn impossible_payload_sizes_fail_before_reserving_a_row_vector() {
    use custom_serializer::decode_with_limits;
    #[derive(Record, Debug)]
    #[record(id = 103, version = 1)]
    struct Numbers {
        #[field(id = 1)]
        value: f64,
    }
    let limits = Limits {
        max_row_storage: 0,
        ..Limits::default()
    };
    for layout in layouts() {
        let mut b = layout.encode(&[Numbers { value: 1.0 }]).unwrap();
        b.truncate(b.len() - 7);
        let body = (b.len() - 36) as u32;
        b[20..24].copy_from_slice(&body.to_le_bytes());
        if layout == Layout::Columnar {
            b[40..44].copy_from_slice(&1u32.to_le_bytes());
        }
        assert!(
            matches!(
                decode_with_limits::<Numbers>(&b, limits),
                Err(Error::Invalid(_) | Error::Truncated)
            ),
            "{layout:?} should reject impossible sizes before the storage check"
        );
    }
    #[derive(Record, Debug)]
    #[record(id = 104, version = 1)]
    struct Text<'a> {
        #[field(id = 1)]
        value: &'a str,
    }
    let mut b = Layout::General.encode(&[Text { value: "" }]).unwrap();
    b[16..20].copy_from_slice(&4u32.to_le_bytes());
    assert!(matches!(
        decode_with_limits::<Text>(&b, limits),
        Err(Error::Truncated)
    ));
}

#[test]
fn inline_writes_still_enforce_a_narrower_field_bound_and_runtime_limit() {
    use custom_serializer::{BoundedText, General};
    #[derive(Record, Debug, PartialEq)]
    #[record(id = 305, version = 3)]
    struct Name {
        #[field(id = 1, max_len = 128)]
        label: BoundedText<256>,
    }
    #[derive(Record, Debug, PartialEq)]
    #[record(id = 305, version = 3)]
    struct Borrowed<'a> {
        #[field(id = 1, max_len = 128)]
        label: &'a str,
    }
    let text = "Ø".repeat(64);
    let good = [Name {
        label: text.as_str().try_into().unwrap(),
    }];
    let too_long = [Name {
        label: format!("{text}!").as_str().try_into().unwrap(),
    }];
    let limits = Limits {
        max_value_bytes: 127,
        ..Limits::default()
    };
    for layout in layouts() {
        let expected = layout.encode(&[Borrowed { label: &text }]).unwrap();
        let mut out = layout.encode(&good).unwrap();
        assert_eq!(out, expected);
        assert_eq!(decode::<Name>(&out).unwrap(), good);
        assert!(layout.encode(&too_long).is_err());
        assert!(layout.encode_into(&good, &mut out, limits).is_err());
        assert!(out.is_empty());
    }
    assert_eq!(
        General::encode_iter(good.into_iter()).unwrap(),
        General::encode(&[Borrowed { label: &text }]).unwrap()
    );
}

#[test]
fn direct_and_batch_readers_agree_on_single_record_mutations() {
    for format in layouts() {
        for row in sample() {
            let mut frame = format.encode(std::slice::from_ref(&row)).unwrap();
            for i in 0..frame.len() {
                for bit in 0..8 {
                    frame[i] ^= 1 << bit;
                    let result = custom_serializer::decode_one::<Example>(&frame);
                    let batch = decode::<Example>(&frame);
                    match batch.as_deref() {
                        Ok([only]) => {
                            let value = result.unwrap();
                            assert!(value.wire_eq(only).unwrap());
                            assert_eq!(
                                Layout::peek(&frame).unwrap().encode(&[value]).unwrap(),
                                frame
                            );
                        }
                        _ => assert!(result.is_err(), "{format:?} byte {i} bit {bit}"),
                    }
                    frame[i] ^= 1 << bit;
                }
            }
        }
    }
}
