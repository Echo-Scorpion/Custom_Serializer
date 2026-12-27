#![cfg(feature = "derive")]

use custom_serializer::{General, Limits, Presence, Record, RowIndex};

#[derive(Record, Debug, PartialEq)]
#[record(id = 32, version = 4)]
struct Part<'a> {
    #[field(id = 1, max_len = 34)]
    code: &'a str,
    #[field(id = 2)]
    qty: i64,
    #[field(id = 3, max_len = 12)]
    label: Presence<&'a str>,
    #[field(id = 4)]
    ready: bool,
}

fn fixture() -> Vec<Part<'static>> {
    vec![
        Part {
            code: "A",
            qty: 0,
            label: Presence::Missing,
            ready: true,
        },
        Part {
            code: "Ж-12",
            qty: i64::MIN,
            label: Presence::Null,
            ready: false,
        },
        Part {
            code: "",
            qty: 72,
            label: Presence::Value("Ø"),
            ready: true,
        },
        Part {
            code: "⚙",
            qty: 1 << 55,
            label: Presence::Value(""),
            ready: false,
        },
    ]
}

fn check<'a>(
    raw: &'a [u8],
    index: RowIndex<'a, Part<'a>>,
    encode: impl Fn(&[Part<'_>]) -> Vec<u8>,
) {
    let rows = fixture();
    let mut spare = Vec::with_capacity(raw.len());
    for positions in [&[][..], &[2, 0, 1, 2, 0], &[3, 2, 1, 0], &[0, 1, 3]] {
        index.copy_selected_into(positions, &mut spare).unwrap();
        let expected = positions
            .iter()
            .map(|&i| fixture().remove(i))
            .collect::<Vec<_>>();
        assert_eq!(spare, encode(&expected));
    }
    for invalid in [rows.len(), usize::MAX] {
        assert!(index.copy_selected_into(&[0, invalid], &mut spare).is_err());
        assert!(spare.is_empty());
        index.copy_selected_into(&[2], &mut spare).unwrap();
        assert_eq!(spare, encode(&rows[2..3]));
    }
    for i in 0..=rows.len() {
        for j in i..=rows.len() {
            index.copy_range_into(i..j, &mut spare).unwrap();
            assert_eq!(spare, encode(&rows[i..j]));
        }
    }
    let part = index.get(1).unwrap().unwrap();
    assert!(raw.as_ptr_range().contains(&part.code.as_ptr()));
    for (actual, expected) in index.iter().rev().zip(rows.iter().rev()) {
        assert_eq!(actual.unwrap(), *expected);
    }
}

macro_rules! exercise {
    ($codec:ty,$name:ident) => {
        #[test]
        fn $name() {
            let mut raw = <$codec>::encode(&fixture()).unwrap();
            let batch = <$codec>::prepare(&fixture()).unwrap();
            assert_eq!(batch.as_bytes(), raw);
            assert_eq!(batch.len(), 4);
            let mut out = Vec::new();
            batch.copy_selected_into(&[3, 1, 1], &mut out).unwrap();
            let expected = [
                fixture().remove(3),
                fixture().remove(1),
                fixture().remove(1),
            ];
            assert_eq!(out, <$codec>::encode(&expected).unwrap());
            batch.copy_range_into(1..3, &mut out).unwrap();
            assert_eq!(out, <$codec>::encode(&fixture()[1..3]).unwrap());
            let tiny = Limits {
                max_row_storage: 15,
                ..Limits::default()
            };
            assert!(<$codec>::prepare_with_limits(&fixture(), tiny).is_err());
            assert!(<$codec>::prepare::<Part>(&[]).unwrap().is_empty());
            check(&raw, <$codec>::index::<Part>(&raw).unwrap(), |rows| {
                <$codec>::encode(rows).unwrap()
            });
            let limits = Limits {
                max_value_bytes: 1,
                ..Limits::default()
            };
            assert!(<$codec>::index_with_limits::<Part>(&raw, limits).is_err());
            for n in 0..raw.len() {
                assert!(<$codec>::index::<Part>(&raw[..n]).is_err());
            }
            *raw.last_mut().unwrap() = 2;
            assert!(<$codec>::index::<Part>(&raw).is_err());
        }
    };
}
exercise!(General, general);

#[cfg(all(feature = "bindings", feature = "delta"))]
#[test]
fn template_can_prepare_and_relay_an_owned_checked_snapshot() {
    use custom_serializer::{Error, Layout, Snapshot, Template, Value};
    let schema = General::encode::<Part>(&[]).unwrap();
    let template = Template::from_bytes(&schema).unwrap();
    let parts = fixture();
    let prepared = template
        .try_prepare(parts.len(), Limits::portable(), |i, cells| {
            let part = &parts[i];
            cells.push(Value::Text(part.code))?;
            cells.push(Value::I64(part.qty))?;
            cells.push(match part.label {
                Presence::Missing => Value::Missing,
                Presence::Null => Value::Null,
                Presence::Value(text) => Value::Text(text),
            })?;
            cells.push(Value::Bool(part.ready))
        })
        .unwrap();
    drop(parts);
    let mut out = Vec::new();
    prepared
        .copy_snapshot_into(4, 2, &[3, 0], &mut out)
        .unwrap();
    let expected = Snapshot::new(4, 2, vec![fixture().remove(3), fixture().remove(0)]);
    assert_eq!(out, expected.encode(Layout::General).unwrap());
    assert!(template
        .try_prepare(1, Limits::default(), |_, _| Ok::<_, Error>(()))
        .is_err());
    assert!(template
        .try_prepare(usize::MAX, Limits::default(), |_, _| Ok::<_, Error>(()))
        .is_err());
}
#[cfg(feature = "compact")]
exercise!(custom_serializer::Compact, compact);

#[cfg(feature = "delta")]
#[test]
fn selection_charges_repeated_rows_and_the_complete_snapshot_to_the_source_limits() {
    use custom_serializer::{Error, Layout, Snapshot};

    let rows = fixture();
    let frame = General::encode(&rows).unwrap();
    let expected = Snapshot::new(
        11,
        u64::MAX,
        vec![
            fixture().remove(3),
            fixture().remove(2),
            fixture().remove(1),
        ],
    )
    .encode(Layout::General)
    .unwrap();
    let mut out = vec![9];
    let open = |max_frame_bytes| {
        General::index_with_limits::<Part>(
            &frame,
            Limits {
                max_frame_bytes,
                max_rows: 5,
                max_cells: 16,
                ..Limits::default()
            },
        )
        .unwrap()
    };
    let index = open(expected.len());
    index
        .copy_snapshot_into(11, u64::MAX, &[3, 2, 1], &mut out)
        .unwrap();
    assert_eq!(out, expected);
    let limited = open(expected.len() - 1);
    assert_eq!(
        limited.copy_snapshot_into(11, 2, &[3, 2, 1], &mut out),
        Err(Error::Limit("frame bytes"))
    );
    assert!(out.is_empty());
    assert_eq!(
        index.copy_selected_into(&[1; 5], &mut out),
        Err(Error::Limit("cell count"))
    );
    assert_eq!(
        index.copy_selected_into(&[0; 6], &mut out),
        Err(Error::Limit("row count"))
    );
    assert_eq!(
        open(frame.len()).copy_selected_into(&[3; 4], &mut out),
        Err(Error::Limit("frame bytes"))
    );
    assert!(out.is_empty());
}
