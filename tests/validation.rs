#![cfg(feature = "bindings")]

use custom_serializer::{Error, Field, Kind, Limits, Mode, Template};

// Assemble General headers directly, independently of the typed writer.
fn frame(schema: &[(Kind, Mode)], rows: u32, body: &[u8]) -> Vec<u8> {
    let mut out = b"CSF1\x01\0".to_vec();
    out.extend_from_slice(&(schema.len() as u16).to_le_bytes());
    for value in [915, 1, rows, body.len() as u32] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for (i, &(kind, mode)) in schema.iter().enumerate() {
        out.extend_from_slice(
            &Field {
                id: (i + 1) as u16,
                kind,
                mode,
                max_len: if kind.width().is_none() { 12 } else { 0 },
                tag: 53,
            }
            .descriptor(),
        );
    }
    out.extend_from_slice(body);
    out
}

fn compare(template: &Template, data: &[u8], limits: Limits) {
    let mut visited = 0;
    let conventional = template
        .try_decode::<Error>(data, limits, |_| {
            visited += 1;
            Ok(())
        })
        .map(|()| visited);
    let mut offsets = vec![123];
    let actual = template
        .index_frame_into(data, &mut offsets, &limits)
        .map(|view| view.len());
    assert_eq!(actual, conventional);
    assert_eq!(offsets.len(), actual.clone().unwrap_or(0));
    assert_eq!(
        template.validate_frame(
            data,
            Limits {
                max_row_storage: 0,
                ..limits
            }
        ),
        conventional
    );
}

#[test]
fn all_integer_bits_are_values_and_both_sides_of_the_frame_are_checked() {
    let schema = [
        Kind::U8,
        Kind::I8,
        Kind::U16,
        Kind::I16,
        Kind::U32,
        Kind::I32,
        Kind::U64,
        Kind::I64,
    ]
    .map(|k| (k, Mode::Required));
    let empty = frame(&schema, 0, &[]);
    let template = Template::from_bytes(&empty).unwrap();
    let mut limits = Limits {
        max_row_storage: 0,
        ..Limits::portable()
    };
    let data = frame(&schema, 3, &[0xff; 90]);
    assert_eq!(template.validate_frame(&empty, limits), Ok(0));
    assert_eq!(template.validate_frame(&data, limits), Ok(3));
    assert!(matches!(
        template.prepare_frame(&data, limits),
        Err(Error::Limit("row storage"))
    ));
    for (len, err) in [
        (89, Error::Truncated),
        (91, Error::Invalid("trailing bytes")),
    ] {
        assert_eq!(
            template.validate_frame(&frame(&schema, 3, &vec![0; len]), limits),
            Err(err)
        );
    }
    limits.max_row_storage = 12;
    let mut ends = Vec::new();
    template
        .index_frame_into(&data, &mut ends, &limits)
        .unwrap();
    assert_eq!(ends, [30, 60, 90]);
    limits.max_cells = 23;
    assert_eq!(
        template.validate_frame(&data, limits),
        Err(Error::Limit("cell count"))
    );
    assert!(template
        .index_frame_into(&data, &mut ends, &limits)
        .is_err());
    assert!(ends.is_empty());
}

#[test]
fn grouped_checks_agree_with_cell_decoding_including_the_first_error() {
    use Kind::*;
    use Mode::*;
    let schema = [
        (U64, Required),
        (I16, Required),
        (I8, Required),
        (F32, Required),
        (F32, Required),
        (F64, Required),
        (F64, Required),
        (F64, Required),
        (Bool, Required),
        (Bool, Required),
        (Text, Nullable),
        (Bytes, Optional),
        (I32, Optional),
        (F64, Nullable),
        (Text, Required),
        (I64, Required),
        (U16, Required),
    ];
    let template = Template::from_bytes(&frame(&schema, 0, &[])).unwrap();
    let mut body = Vec::new();
    for i in 0..3 {
        body.extend_from_slice(&[0x88; 11]);
        for f in [-0.0_f32, f32::MAX] {
            body.extend_from_slice(&f.to_le_bytes());
        }
        for f in [0.0_f64, f64::MIN_POSITIVE, -f64::MAX] {
            body.extend_from_slice(&f.to_le_bytes());
        }
        body.extend_from_slice(&[1, 0]);
        if i == 2 {
            body.extend_from_slice(&[
                2, 2, 0, 0, 0, 0xc3, 0xa9, 2, 3, 0, 0, 0, 0x80, 0x81, 0xff, 2, 9, 8, 7, 6, 2,
            ]);
            body.extend_from_slice(&(-0.0f64).to_le_bytes());
        } else {
            body.extend_from_slice(&[1, i, i, 1]);
        }
        body.extend_from_slice(&[2, 0, 0, 0, 0xc3, 0xb8]);
        body.extend_from_slice(&[0xaa; 10]);
    }
    let data = frame(&schema, 3, &body);
    let portable = Limits::portable();
    assert_eq!(template.validate_frame(&data, portable), Ok(3));
    compare(&template, &data, portable);
    for i in 0..data.len() * 8 {
        let mut edited = data.clone();
        edited[i / 8] ^= 1 << (i % 8);
        compare(&template, &edited, portable);
    }
    for end in 0..body.len() {
        compare(&template, &frame(&schema, 3, &body[..end]), portable);
    }
    for n in [0, 1, 2, 3] {
        compare(
            &template,
            &data,
            Limits {
                max_value_bytes: n,
                ..portable
            },
        );
    }
    for at in [11, 15, 19, 27, 35, 43, 44] {
        let mut invalid = body.clone();
        let width = if at < 19 {
            4
        } else if at < 43 {
            8
        } else {
            1
        };
        invalid[at..at + width].fill(0xff);
        let edited = frame(&schema, 3, &invalid);
        assert!(template.validate_frame(&edited, portable).is_err());
        compare(&template, &edited, portable);
    }
}

#[test]
fn whole_runs_check_every_boolean_and_exponent_and_leave_exact_offsets() {
    use Kind::*;
    for (kind, width) in [(Bool, 1), (F32, 4), (F64, 8)] {
        let schema = [(kind, Mode::Required); 7];
        let template = Template::from_bytes(&frame(&schema, 0, &[])).unwrap();
        let body = vec![0; 21 * width];
        let valid = frame(&schema, 3, &body);
        let limits = Limits::portable();
        let mut ends = Vec::new();
        template
            .index_frame_into(&valid, &mut ends, &limits)
            .unwrap();
        assert_eq!(ends, [7, 14, 21].map(|i| (i * width) as u32));
        for i in 0..21 {
            let mut data = body.clone();
            data[i * width..(i + 1) * width].fill(0xff);
            let changed = frame(&schema, 3, &data);
            assert!(template.validate_frame(&changed, limits).is_err());
            compare(&template, &changed, limits);
        }
    }
}

#[test]
fn a_partial_scalar_run_reports_invalid_complete_cells_before_truncation() {
    let schema = [
        (Kind::Bytes, Mode::Required),
        (Kind::F32, Mode::Required),
        (Kind::F32, Mode::Required),
    ];
    let template = Template::from_bytes(&frame(&schema, 0, &[])).unwrap();
    let mut body = vec![1, 0, 0, 0, 17, 0, 0, 0, 0, 0, 0, 0];
    let limits = Limits::portable();
    assert_eq!(
        template.validate_frame(&frame(&schema, 1, &body), limits),
        Err(Error::Truncated)
    );
    body[5..9].copy_from_slice(&f32::INFINITY.to_le_bytes());
    let short = frame(&schema, 1, &body);
    assert_eq!(
        template.validate_frame(&short, limits),
        Err(Error::Invalid("non-finite number"))
    );
    compare(&template, &short, limits);
}

// Exercise fields in different positions, including adjacent tags and runs
// whose last few bytes do not fill a machine word. Generate valid bodies
// independently, then corrupt a byte, remove a suffix or vary the value limit.
#[test]
fn scans_match_the_cell_reader_across_field_orders_and_presence_tags() {
    use Kind::*;
    use Mode::*;
    let kinds = [
        U8, I8, U16, I16, U32, I32, U64, I64, Bool, F32, F64, Bytes, Text,
    ];
    let mut seed = 0x2154_8acd_u32;
    let mut choose = |max: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((seed >> 8) as usize) % max
    };
    let limits = Limits::portable();
    for case in 0..72 {
        let mut schema = Vec::new();
        for i in 0..=choose(19) {
            let kind = kinds[(case + i + choose(kinds.len())) % kinds.len()];
            let mode = [Required, Required, Nullable, Optional][choose(4)];
            schema.extend(std::iter::repeat_n((kind, mode), 1 + choose(4)));
        }
        let empty = frame(&schema, 0, &[]);
        let template = Template::from_bytes(&empty).unwrap();
        let mut ends = Vec::new();
        let mut body = Vec::new();
        for row in 0..5 {
            for &(kind, mode) in &schema {
                if mode != Required {
                    let tag = if mode == Optional {
                        choose(3)
                    } else {
                        1 + choose(2)
                    };
                    body.push(tag as u8);
                    if tag < 2 {
                        continue;
                    }
                }
                match kind {
                    Bool => body.push(choose(2) as u8),
                    Text | Bytes => {
                        let values: &[&[u8]] = &[
                            b"",
                            b"X",
                            b"12345678",
                            "锁⛵\0é".as_bytes(),
                            b"123456789012",
                        ];
                        let value = values[choose(values.len())];
                        body.extend_from_slice(&(value.len() as u32).to_le_bytes());
                        body.extend_from_slice(value);
                    }
                    F32 => body.extend_from_slice(&(-0.0_f32).to_le_bytes()),
                    F64 => body.extend_from_slice(&f64::MIN.to_le_bytes()),
                    _ => body.extend(std::iter::repeat_n(0xff, kind.width().unwrap())),
                }
            }
            ends.push(body.len() as u32);
            let packet = frame(&schema, row + 1, &body);
            let mut offsets = Vec::new();
            template
                .index_frame_into(&packet, &mut offsets, &limits)
                .unwrap();
            assert_eq!(offsets, ends);
        }
        compare(&template, &empty, limits);
        for _ in 0..32 {
            let mut sample = body.clone();
            let n = choose(sample.len());
            match choose(4) {
                0 => sample.truncate(n),
                1 => sample[n] = 0xff,
                2 => sample[n] ^= 1 << choose(8),
                _ => sample.push(1),
            }
            let packet = frame(&schema, 5, &sample);
            compare(&template, &packet, limits);
            compare(
                &template,
                &packet,
                Limits {
                    max_value_bytes: choose(13),
                    ..limits
                },
            );
        }
    }
}

#[test]
fn wide_checks_cover_partial_words_and_individual_cells() {
    for len in [
        1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129,
    ] {
        for (kind, width) in [(Kind::Bool, 1), (Kind::F32, 4), (Kind::F64, 8)] {
            let schema = [(kind, Mode::Required)];
            let template = Template::from_bytes(&frame(&schema, 0, &[])).unwrap();
            let mut data = vec![if width == 1 { 1 } else { 0 }; len * width];
            for i in 0..len {
                let start = i * width;
                let invalid: &[u8] = match width {
                    1 => &[2, 4, 8, 16, 32, 64, 128][i % 7..=i % 7],
                    4 => &f32::INFINITY.to_le_bytes(),
                    _ => &f64::NEG_INFINITY.to_le_bytes(),
                };
                data[start..start + width].copy_from_slice(invalid);
                let packet = frame(&schema, len as u32, &data);
                assert!(template
                    .validate_frame(&packet, Limits::portable())
                    .is_err());
                compare(&template, &packet, Limits::portable());
                data[start..start + width].fill(if width == 1 { 1 } else { 0 });
            }
            compare(
                &template,
                &frame(&schema, len as u32, &data),
                Limits::portable(),
            );
        }
    }
}

// Exercise ASCII and UTF-8 checks at both ends of each short text field.
// A non-ASCII byte in any position must reach the same UTF-8 check as a
// decoded string, even when a following field is invalid too.
#[test]
fn short_text_and_scalar_boundaries_report_the_first_bad_field() {
    use Kind::*;
    use Mode::*;
    let schema = [
        (Text, Required),
        (I16, Required),
        (F64, Required),
        (F32, Nullable),
        (Bool, Required),
        (I64, Required),
        (F64, Required),
        (F64, Required),
        (Text, Optional),
    ];
    let mut empty = frame(&schema, 0, &[]);
    // Allow testing labels longer than the frame helper's default.
    empty[28..32].copy_from_slice(&128u32.to_le_bytes());
    let template = Template::from_bytes(&empty).unwrap();
    let limits = Limits::portable();
    let mut packet = |data: &[u8]| {
        empty[16..20].copy_from_slice(&1u32.to_le_bytes());
        empty[20..24].copy_from_slice(&(data.len() as u32).to_le_bytes());
        let mut result = empty.clone();
        result.extend_from_slice(data);
        result
    };
    for n in 0..=70u32 {
        let mut body = n.to_le_bytes().to_vec();
        body.extend(std::iter::repeat_n(b'a', n as usize));
        let scalar = body.len();
        body.extend_from_slice(&[0xff; 2]);
        body.extend_from_slice(&f64::MIN.to_le_bytes());
        body.push(2);
        body.extend_from_slice(&(-0.0f32).to_le_bytes());
        body.push(1);
        body.extend_from_slice(&[0xff; 8]);
        body.extend_from_slice(&f64::from_bits(1).to_le_bytes());
        body.extend_from_slice(&f64::MAX.to_le_bytes());
        body.push(0);
        let valid = packet(&body);
        assert_eq!(template.validate_frame(&valid, limits), Ok(1));
        compare(&template, &valid, limits);
        for i in 4..scalar {
            let mut bytes = body.clone();
            if i + 1 < scalar {
                bytes[i..i + 2].copy_from_slice("π".as_bytes());
                assert_eq!(template.validate_frame(&packet(&bytes), limits), Ok(1));
            }
            bytes[scalar + 15] = 3;
            bytes[i] = 0xff;
            let malformed = packet(&bytes);
            assert_eq!(
                template.validate_frame(&malformed, limits),
                Err(Error::Invalid("UTF-8"))
            );
            compare(&template, &malformed, limits);
        }
        for (index, width) in [(2, 8), (11, 4), (15, 1), (24, 8), (32, 8)] {
            let mut bytes = body.clone();
            bytes[scalar + index..scalar + index + width].fill(0xff);
            for end in scalar + index..=bytes.len() {
                compare(&template, &packet(&bytes[..end]), limits);
            }
        }
    }
}

#[test]
fn an_integer_prefix_is_skipped_once_per_row_even_at_the_field_limit() {
    let fields = Limits::portable().max_fields;
    for kind in [Kind::Bool, Kind::F32, Kind::F64] {
        let mut schema = vec![(Kind::I64, Mode::Required); fields - 1];
        schema.push((kind, Mode::Required));
        let template = Template::from_bytes(&frame(&schema, 0, &[])).unwrap();
        let prefix = (fields - 1) * 8;
        let stride = prefix + kind.width().unwrap();
        let mut body = vec![0xff; stride * 3];
        for row in body.chunks_exact_mut(stride) {
            row[prefix..].fill(0);
        }
        let limits = Limits::portable();
        let mut offsets = Vec::new();
        let valid = frame(&schema, 3, &body);
        template
            .index_frame_into(&valid, &mut offsets, &limits)
            .unwrap();
        assert_eq!(offsets, [1, 2, 3].map(|i| (i * stride) as u32));
        for i in 0..3 {
            let slot = i * stride + prefix..(i + 1) * stride;
            body[slot.clone()].fill(0xff);
            let packet = frame(&schema, 3, &body);
            assert!(template.validate_frame(&packet, limits).is_err());
            compare(&template, &packet, limits);
            body[slot].fill(0);
        }
    }
}

#[test]
fn callback_rows_charge_the_exact_storage_limit_across_inline_and_wide_widths() {
    use custom_serializer::Value;
    for width in [1, 8, 15, 16, 17, 256, 1024] {
        let fields = vec![(Kind::U8, Mode::Required); width];
        let empty = frame(&fields, 0, &[]);
        let template = Template::from_bytes(&empty).unwrap();
        let packet = frame(&fields, 2, &vec![11; width * 2]);
        let mut limits = Limits::portable();
        limits.max_row_storage = width * std::mem::size_of::<Value>() - 1;
        assert_eq!(
            template.try_decode::<Error>(&packet, limits, |_| panic!("over budget")),
            Err(Error::Limit("row storage"))
        );
        limits.max_row_storage += 1;
        let mut calls = 0;
        template
            .try_decode::<Error>(&packet, limits, |row| {
                assert_eq!(row.len(), width);
                assert!(row.iter().all(|cell| matches!(cell, Value::U8(11))));
                calls += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(calls, 2);
        limits.max_row_storage = 0;
        template
            .try_decode::<Error>(&empty, limits, |_| panic!("no row"))
            .unwrap();
    }
}

#[test]
fn repeated_noninteger_scalars_preserve_bits_and_stop_at_the_first_failure() {
    use custom_serializer::Value;

    for width in [1, 2, 16, 17, 1024] {
        for kind in [Kind::F32, Kind::F64, Kind::Bool] {
            let fields = vec![(kind, Mode::Required); width];
            let template = Template::from_bytes(&frame(&fields, 0, &[])).unwrap();
            let (value, invalid, error) = match kind {
                Kind::F32 => (
                    (-0.0_f32).to_le_bytes().to_vec(),
                    f32::INFINITY.to_le_bytes().to_vec(),
                    "non-finite number",
                ),
                Kind::F64 => (
                    (-0.0_f64).to_le_bytes().to_vec(),
                    f64::NAN.to_le_bytes().to_vec(),
                    "non-finite number",
                ),
                _ => (vec![1], vec![2], "boolean"),
            };
            let len = value.len();
            let mut body = value.repeat(width * 3);
            for cell in 0..width {
                body[cell * len..(cell + 1) * len].fill(0);
            }
            let mut bad = body.clone();
            bad[(width * 3 - 1) * len..].copy_from_slice(&invalid);
            let mut extra = body.clone();
            extra.push(0);

            let limits = Limits {
                max_row_storage: width * std::mem::size_of::<Value>(),
                ..Limits::portable()
            };
            let mut layouts = vec![1_u8];
            if cfg!(feature = "compact") {
                layouts.push(4)
            }
            for layout in layouts {
                for (n, bytes, early, visits, expected) in [
                    (3, &body[..], false, 3, Ok(())),
                    (3, &bad, false, 2, Err(Error::Invalid(error))),
                    (3, &bad, true, 1, Err(Error::Invalid("stop"))),
                    (3, &extra, false, 3, Err(Error::Invalid("trailing bytes"))),
                    (3, &body[..body.len() - 1], false, 0, Err(Error::Truncated)),
                    (0, &[], false, 0, Ok(())),
                    (0, &value, false, 0, Err(Error::Invalid("trailing bytes"))),
                ] {
                    let mut unaligned = vec![0; 3];
                    unaligned.extend(frame(&fields, n, bytes));
                    unaligned[7] = layout;
                    let data = &unaligned[3..];
                    let mut seen = 0;
                    let visit = |row: &[Value<'_>]| {
                        assert_eq!(row.len(), width);
                        for cell in row {
                            match (kind, cell) {
                                (Kind::Bool, Value::Bool(v)) => assert_eq!(*v, seen != 0),
                                (Kind::F32, Value::F32(v)) => {
                                    assert_eq!(v.to_bits(), if seen == 0 { 0 } else { 1 << 31 })
                                }
                                (Kind::F64, Value::F64(v)) => {
                                    assert_eq!(v.to_bits(), if seen == 0 { 0 } else { 1 << 63 })
                                }
                                _ => panic!("unexpected cell"),
                            }
                        }
                        seen += 1;
                        if early {
                            Err(Error::Invalid("stop"))
                        } else {
                            Ok(())
                        }
                    };
                    let (result, checked) = if layout == 1 {
                        (
                            template.try_decode(data, limits, visit),
                            template.validate_frame(data, limits),
                        )
                    } else {
                        #[cfg(feature = "compact")]
                        {
                            let codec = template.compact();
                            (
                                codec.try_decode(data, limits, visit),
                                codec.validate_frame(data, limits),
                            )
                        }
                        #[cfg(not(feature = "compact"))]
                        unreachable!()
                    };
                    assert_eq!(result, expected);
                    assert_eq!(seen, visits);
                    if !early {
                        assert_eq!(checked.map(|_| ()), expected)
                    }
                }
            }
        }
    }
}
