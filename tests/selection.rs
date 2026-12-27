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
