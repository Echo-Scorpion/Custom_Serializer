#![cfg(feature = "derive")]

use custom_serializer::{Error, General, Layout, Limits, Record};

#[derive(Debug, PartialEq, Record)]
#[record(id = 703, version = 3)]
struct Ticket<'a> {
    #[field(id = 6)]
    amount: f64,
    #[field(id = 1)]
    active: bool,
    #[field(id = 3, max_len = 96)]
    part: &'a str,
    #[field(id = 4)]
    balance: i64,
    #[field(id = 5)]
    step: u16,
    #[field(id = 2, tag = 66)]
    zone: u32,
    #[field(id = 7)]
    note: Option<i16>,
    #[field(id = 9)]
    weight: f32,
    #[field(id = 8)]
    location: u8,
}

fn ticket(part: &str) -> Ticket<'_> {
    Ticket {
        active: true,
        zone: u32::MAX,
        part,
        balance: i64::MIN,
        step: 79,
        amount: -0.0,
        note: None,
        weight: f32::MAX,
        location: 254,
    }
}

#[test]
fn primitive_runs_follow_ids_and_resume_after_variable_fields() {
    let mut data = vec![
        ticket(""),
        ticket("B"),
        ticket("β"),
        ticket("中\0"),
        ticket("0123456789012345678901234567890123456789"),
    ];
    data[1].note = Some(-81);
    data[2].active = false;
    data[3].amount = f64::MIN_POSITIVE;
    data[4].weight = -0.0;
    let mut expected = Vec::new();
    for t in &data {
        expected.push(u8::from(t.active));
        expected.extend(t.zone.to_le_bytes());
        expected.extend((t.part.len() as u32).to_le_bytes());
        expected.extend(t.part.as_bytes());
        expected.extend(t.balance.to_le_bytes());
        expected.extend(t.step.to_le_bytes());
        expected.extend(t.amount.to_le_bytes());
        if let Some(note) = t.note {
            expected.push(2);
            expected.extend(note.to_le_bytes());
        } else {
            expected.push(1);
        }
        expected.push(t.location);
        expected.extend(t.weight.to_le_bytes());
    }
    let encoded = General::encode(&data).unwrap();
    assert_eq!(&encoded[24 + 9 * 12..], expected);
    for layout in [
        Layout::General,
        #[cfg(feature = "compact")]
        Layout::Compact,
        #[cfg(feature = "columnar")]
        Layout::Columnar,
        #[cfg(feature = "fixed")]
        Layout::Fixed,
    ] {
        let mut out = vec![0x66; 4096];
        layout
            .encode_into(&data, &mut out, Limits::portable())
            .unwrap();
        let rows = custom_serializer::decode::<Ticket<'_>>(&out).unwrap();
        assert_eq!(rows, data);
        assert_eq!(rows[0].amount.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(rows[4].weight.to_bits(), (-0.0_f32).to_bits());
    }
}

#[test]
fn a_short_window_reports_the_first_failing_cell_and_clears_output() {
    let mut ticket = ticket("B");
    // The scalar run begins immediately after zone and the one-byte string.
    let prefix = 24 + 9 * 12 + 5 + 4 + 1;
    let mut out = vec![0x55; 1024];
    for invalid in [f64::NAN, f64::NEG_INFINITY, f64::INFINITY] {
        ticket.amount = invalid;
        for room in 0..=32 {
            let limit = Limits {
                max_frame_bytes: prefix + room,
                ..Limits::portable()
            };
            out.resize(1024, 0xff);
            let result =
                General::encode_into_with_limits(core::slice::from_ref(&ticket), &mut out, limit);
            let error = if room < 10 {
                Error::Limit("frame bytes")
            } else {
                Error::Invalid("non-finite number")
            };
            assert_eq!(result, Err(error), "room {room}");
            assert!(out.is_empty());
        }
    }
}

// A local type can have a primitive's spelling. Its custom writer still runs.
mod shadow {
    use custom_serializer::{Error, General, Kind, Record, Result, RowWriter, Value, Wire};

    #[allow(non_camel_case_types)]
    struct u32;
    impl<'de> Wire<'de> for u32 {
        const KIND: Kind = Kind::U32;
        fn as_value(&self) -> Result<Value<'_>> {
            Ok(Value::U32(0))
        }
        fn from_value(_: Value<'de>) -> Result<Self> {
            Ok(Self)
        }
        fn write_cell<const L: u8>(
            &self,
            _: custom_serializer::Field,
            _: &mut RowWriter<'_, L>,
        ) -> Result<()> {
            Err(Error::Invalid("custom writer"))
        }
    }
    #[derive(Record)]
    #[record(id = 704, version = 1)]
    struct Row {
        #[field(id = 1)]
        a: i16,
        #[field(id = 2)]
        b: u32,
        #[field(id = 3)]
        c: u64,
    }
    #[test]
    fn shadowing_does_not_opt_a_custom_type_into_builtin_writes() {
        let value = Row {
            a: 5,
            b: u32,
            c: 42,
        };
        assert_eq!(
            General::encode(&[value]),
            Err(Error::Invalid("custom writer"))
        );
    }
}

#[derive(Debug, PartialEq, Clone, Record)]
#[record(id = 705, version = 2)]
struct Rate {
    #[field(id = 9)]
    taxable: bool,
    #[field(id = 2)]
    warehouse: u16,
    #[field(id = 6)]
    rate: f64,
    #[field(id = 4)]
    cents: i64,
    #[field(id = 7)]
    weight: f32,
}

#[test]
fn full_runs_match_iterators_and_stop_on_the_first_invalid_cell() {
    let mut rows: Vec<_> = (0_i64..513)
        .map(|i| Rate {
            warehouse: i as u16,
            cents: -i,
            rate: -(i as f64),
            weight: if i % 5 == 0 { -0.0 } else { i as f32 },
            taxable: i % 2 == 0,
        })
        .collect();
    const HEADER: usize = 24 + 5 * 12;
    const ROW: usize = 2 + 8 + 8 + 4 + 1;
    let mut out = vec![0xfe; 65536];
    let mut fallback = Vec::new();
    for count in [0, 1, 15, 16, 31, 32, 33, 200, 500, 513] {
        General::encode_iter_into(rows[..count].iter().cloned(), &mut fallback).unwrap();
        General::encode_into(&rows[..count], &mut out).unwrap();
        assert_eq!(out, fallback);
        assert_eq!(out.len(), HEADER + ROW * count);
        assert_eq!(General::decode::<Rate>(&out).unwrap(), rows[..count]);
        #[cfg(feature = "fixed")]
        {
            let fixed = custom_serializer::Fixed::encode(&rows[..count]).unwrap();
            assert_eq!(fixed[HEADER..], out[HEADER..]);
        }
    }
    for at in [0, 1, 15, 127, 512] {
        let valid = rows[at].clone();
        rows[at].rate = f64::INFINITY;
        for extra in [0, 9, 10, 17, 22, 23] {
            let limit = Limits {
                max_frame_bytes: HEADER + ROW * at + extra,
                ..Limits::portable()
            };
            out.resize(65536, 0xee);
            let bad = General::encode_into_with_limits(&rows, &mut out, limit);
            assert!(out.is_empty());
            assert_eq!(
                bad,
                Err(if extra < 10 {
                    Error::Limit("frame bytes")
                } else {
                    Error::Invalid("non-finite number")
                })
            );
        }
        rows[at] = valid.clone();
        rows[at].weight = f32::NAN;
        assert_eq!(
            General::encode_into(&rows, &mut out),
            Err(Error::Invalid("non-finite number"))
        );
        assert!(out.is_empty());
        rows[at] = valid;
    }
}

#[derive(Record)]
#[record(id = 706, version = 1)]
struct Amounts {
    #[field(id = 1)]
    due: f64,
    #[field(id = 2)]
    issued: f64,
    #[field(id = 3)]
    ready: f64,
    #[field(id = 4)]
    open: f64,
    #[field(id = 5)]
    booked: f64,
    #[field(id = 6)]
    extra: f64,
    #[field(id = 7)]
    lost: f64,
    #[field(id = 8)]
    held: f64,
}

fn amounts([due, issued, ready, open, booked, extra, lost, held]: [f64; 8]) -> Amounts {
    Amounts {
        due,
        issued,
        ready,
        open,
        booked,
        extra,
        lost,
        held,
    }
}

#[test]
fn every_double_is_checked_before_a_block_is_released() {
    let valid = [
        0.0,
        -0.0,
        f64::MIN,
        f64::MAX,
        f64::from_bits(1),
        -1.5,
        42.0,
        9.25,
    ];
    let mut bytes = vec![0xcc; 4096];
    let mut expected = Vec::new();
    for n in valid {
        expected.extend_from_slice(&n.to_le_bytes());
    }
    for bad in [
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        f64::from_bits(0x7ff0_0000_0000_0001),
    ] {
        for i in 0..8 {
            let mut row = valid;
            row[i] = bad;
            let rows = [amounts(valid), amounts(row), amounts(valid)];
            assert_eq!(
                General::encode_into(&rows, &mut bytes),
                Err(Error::Invalid("non-finite number"))
            );
            assert!(bytes.is_empty());
            General::encode_into(&[amounts(valid)], &mut bytes).unwrap();
            assert_eq!(&bytes[24 + 12 * 8..], expected);
        }
    }
}
