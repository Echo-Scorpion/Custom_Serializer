#![cfg(all(
    feature = "derive",
    feature = "columnar",
    feature = "compact",
    feature = "fixed"
))]
use custom_serializer::{Error, Goal, Layout, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 8, version = 1, layout = "fixed")]
struct Pair {
    #[field(id = 1)]
    left: i32,
    #[field(id = 2)]
    right: u64,
}
#[derive(Record)]
#[record(id = 9, version = 2)]
struct FreeText {
    #[field(id = 1)]
    line: String,
}

#[test]
fn select_once_from_mutual_layouts_and_declared_bounds() {
    use Layout::*;
    let layouts = [Compact, Columnar, Fixed, General];
    assert_eq!(
        Layout::select::<Pair>(Goal::Default, &layouts).unwrap(),
        Fixed
    );
    assert_eq!(
        Layout::select::<Pair>(Goal::Scan, &layouts).unwrap(),
        Columnar
    );
    assert_eq!(
        Layout::select::<Pair>(Goal::Size, &layouts).unwrap(),
        Compact
    );
    assert_eq!(
        Layout::select::<Pair>(Goal::Default, &[General]).unwrap(),
        General
    );
    assert_eq!(
        Layout::select::<FreeText>(Goal::FixedWidth, &layouts).unwrap(),
        General
    );
    assert_eq!(
        Layout::select::<FreeText>(Goal::Default, &[Fixed]),
        Err(Error::NoCommonLayout)
    );
    assert_eq!(
        Layout::select::<Pair>(Goal::Default, &[]),
        Err(Error::NoCommonLayout)
    );
    let pair = [Pair {
        left: -30,
        right: u64::MAX,
    }];
    for layout in layouts {
        let bytes = layout.encode(&pair).unwrap();
        assert_eq!(Layout::peek(&bytes).unwrap(), layout);
        assert_eq!(custom_serializer::decode::<Pair>(&bytes).unwrap(), pair);
    }
}

#[test]
fn negotiated_one_record_checks_content_and_limits_in_every_layout() {
    use custom_serializer::{decode_one, decode_one_with_limits, General, Limits, Presence};

    #[derive(Clone, Debug, PartialEq, Record)]
    #[record(id = 58, version = 1)]
    struct Label<'a> {
        #[field(id = 1, max_len = 16)]
        name: &'a str,
        #[field(id = 2)]
        available: Presence<bool>,
    }

    let row = Label {
        name: "Café 007",
        available: Presence::Value(false),
    };
    for layout in [
        Layout::General,
        Layout::Compact,
        Layout::Fixed,
        Layout::Columnar,
    ] {
        let frame = layout.encode(std::slice::from_ref(&row)).unwrap();
        let decoded = decode_one::<Label>(&frame).unwrap();
        assert_eq!(decoded, row);
        assert!(frame.as_ptr_range().contains(&decoded.name.as_ptr()));
        let limits = Limits {
            max_value_bytes: row.name.len() - 1,
            ..Limits::default()
        };
        assert_eq!(
            decode_one_with_limits::<Label>(&frame, limits),
            Err(Error::Limit("value bytes"))
        );
        if layout != Layout::General {
            assert_eq!(
                General::decode_one::<Label>(&frame),
                Err(Error::LayoutMismatch)
            );
        }
        for end in 0..frame.len() {
            assert!(decode_one::<Label>(&frame[..end]).is_err());
        }
        for batch in [
            layout.encode::<Label>(&[]).unwrap(),
            layout.encode(&[row.clone(), row.clone()]).unwrap(),
        ] {
            assert_eq!(
                decode_one::<Label>(&batch),
                Err(Error::Invalid("expected one record"))
            );
        }
        // The last field is a present boolean in every layout.
        let mut bad = frame;
        *bad.last_mut().unwrap() = 3;
        assert_eq!(decode_one::<Label>(&bad), Err(Error::Invalid("boolean")));
    }
}
