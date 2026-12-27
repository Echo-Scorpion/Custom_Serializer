#![cfg(feature = "derive")]
use custom_serializer::{decode, decode_compatible, Error, Layout, Presence, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 88, version = 1)]
struct Original {
    #[field(id = 1)]
    code: u32,
}

#[derive(Record, Debug, PartialEq)]
#[record(id = 88, version = 2)]
struct Extended {
    #[field(id = 4, max_len = 32)]
    note: Presence<String>,
    #[field(id = 1)]
    part: u32,
}

#[derive(Record, Debug, PartialEq)]
#[record(id = 88, version = 3)]
struct NeedsValue {
    #[field(id = 1)]
    part: u32,
    #[field(id = 2)]
    missing: u32,
}

#[test]
fn only_explicit_upgrades_can_append_omittable_fields() {
    for layout in [
        Layout::General,
        Layout::Fixed,
        Layout::Columnar,
        Layout::Compact,
    ] {
        if !layout.enabled() {
            continue;
        }
        let original = layout
            .encode(&[Original { code: 7 }, Original { code: 0 }])
            .unwrap();
        assert_eq!(decode::<Extended>(&original), Err(Error::SchemaMismatch));
        let expanded = decode_compatible::<Extended>(&original).unwrap();
        assert_eq!(
            expanded,
            [
                Extended {
                    part: 7,
                    note: Presence::Missing
                },
                Extended {
                    part: 0,
                    note: Presence::Missing
                }
            ]
        );
        let v2 = layout.encode(&expanded).unwrap();
        assert_eq!(decode_compatible::<Extended>(&v2).unwrap(), expanded);
        assert_eq!(
            decode_compatible::<Original>(&v2),
            Err(Error::SchemaMismatch)
        );
        assert_eq!(
            decode_compatible::<NeedsValue>(&original),
            Err(Error::SchemaMismatch)
        );
        let mut falsified = original;
        falsified[26] = 7;
        assert_eq!(
            decode_compatible::<Extended>(&falsified),
            Err(Error::SchemaMismatch)
        );
    }
}
