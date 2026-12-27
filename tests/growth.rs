#![cfg(feature = "derive")]
use custom_serializer::{General, Limits, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 452, version = 2)]
struct Text<'a> {
    #[field(id = 1)]
    body: &'a str,
}

#[test]
fn growing_and_reusing_a_destination_never_exposes_the_previous_frame() {
    let value = "long\0ø".repeat(8000);
    let big = [Text { body: &value }];
    let small = [Text { body: "a" }];
    let mut out = vec![0xff; 512];
    General::encode_into(&big, &mut out).unwrap();
    assert_eq!(General::decode::<Text>(&out).unwrap(), big);
    let len = out.len();
    General::encode_into(&small, &mut out).unwrap();
    assert_eq!(&out[36..], &[1, 0, 0, 0, 97]);
    let mut limits = Limits {
        max_frame_bytes: len - 1,
        ..Limits::default()
    };
    assert!(General::encode_into_with_limits(&big, &mut out, limits).is_err());
    assert!(out.is_empty());
    limits.max_frame_bytes += 1;
    General::encode_into_with_limits(&big, &mut out, limits).unwrap();
    assert_eq!(out.len(), len);
    #[cfg(feature = "fixed")]
    {
        #[derive(Record, Debug, PartialEq)]
        #[record(id = 452, version = 1)]
        struct Slot<'a> {
            #[field(id = 1, max_len = 20)]
            value: Option<&'a str>,
        }
        use custom_serializer::Fixed;
        for val in [Some("never reappear"), None, Some("x")] {
            let data = [Slot { value: val }];
            Fixed::encode_into(&data, &mut out).unwrap();
            assert_eq!(Fixed::decode::<Slot>(&out).unwrap(), data);
            assert!(out[41 + val.map_or(0, str::len)..].iter().all(|&b| b == 0));
        }
    }
}

#[test]
fn every_layout_can_write_exactly_up_to_the_frame_limit() {
    use custom_serializer::{Error, Layout};
    #[derive(Record, Debug, PartialEq)]
    #[record(id = 142, version = 1)]
    struct Slot<'a> {
        #[field(id = 1, max_len = 17000)]
        bytes: Option<&'a [u8]>,
        #[field(id = 2)]
        number: i64,
    }
    let data = vec![0x81u8; 16385];
    let rows: Vec<_> = [0, 1, 126, 127, 128, 129, 16383, 16384, 16385]
        .into_iter()
        .enumerate()
        .map(|(i, n)| Slot {
            bytes: Some(&data[..n]),
            number: if i % 2 == 0 {
                i64::MAX >> i
            } else {
                -(i as i64)
            },
        })
        .collect();
    for format in [
        Layout::General,
        Layout::Fixed,
        Layout::Compact,
        Layout::Columnar,
    ]
    .into_iter()
    .filter(|l| l.enabled())
    {
        let frame = format.encode(&rows).unwrap();
        assert_eq!(custom_serializer::decode::<Slot>(&frame).unwrap(), rows);
        let mut out = vec![0xff; 100];
        let mut limits = Limits {
            max_frame_bytes: frame.len(),
            ..Limits::default()
        };
        format.encode_into(&rows, &mut out, limits).unwrap();
        assert_eq!(frame, out);
        limits.max_frame_bytes -= 1;
        assert_eq!(
            format.encode_into(&rows, &mut out, limits),
            Err(Error::Limit("frame bytes"))
        );
        assert!(out.is_empty());
    }
}
