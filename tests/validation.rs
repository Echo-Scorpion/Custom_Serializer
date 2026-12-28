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
