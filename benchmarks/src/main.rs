//! Batch, scan and update timings. Use the release profile.
mod postcard_rows;
#[cfg(test)]
mod serde_tests;
mod shared;
mod updates;
use custom_serializer::{Columnar, Compact, Fixed, General, Value};
use serde::{Deserialize, Serialize};
use shared::{case, project, projected, source, Inline, Item, Owned, Stored, Study, Timed};
use std::hint::black_box;

#[derive(Deserialize)]
struct Quantity {
    quantity: i32,
}

// Keep the original projected Vec as a control. This visitor requests
// the same field and folds it without retaining a second copy of the page.
fn json_total(input: &[u8], expected: usize) -> Result<i64, &'static str> {
    use serde::de::{Deserializer, SeqAccess, Visitor};
    struct Total;
    impl<'de> Visitor<'de> for Total {
        type Value = (usize, i64);

        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("an array of inventory rows")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut rows: A) -> Result<Self::Value, A::Error> {
            let mut count = 0;
            let mut total = 0;
            while let Some(row) = rows.next_element::<Quantity>()? {
                total += i64::from(row.quantity);
                count += 1;
            }
            Ok((count, total))
        }
    }

    let mut de = serde_json::Deserializer::from_slice(input);
    let (count, total) = de.deserialize_seq(Total).map_err(|_| "invalid sequence")?;
    de.end().map_err(|_| "trailing input")?;
    (count == expected)
        .then_some(total)
        .ok_or("unexpected count")
}

fn post_total(input: &[u8], expected: usize) -> Result<i64, &'static str> {
    let mut total = 0;
    postcard_rows::walk(input, expected, |_, row| total += i64::from(row.quantity))?;
    Ok(total)
}

fn buffer<'a>(
    name: &'static str,
    size: usize,
    mut write: impl FnMut(&mut Vec<u8>) + 'a,
) -> Timed<'a> {
    let mut out = Vec::with_capacity(size);
    case(name, size, move || {
        out.clear();
        write(&mut out);
        black_box(out.as_slice());
    })
}

fn refill<'a, T: PartialEq + std::fmt::Debug + 'a>(
    name: &'static str,
    frame: &'a [u8],
    expected: &[T],
    read: impl Fn(&'a [u8], &mut Vec<T>) + 'a,
) -> Timed<'a> {
    let mut out = Vec::new();
    read(frame, &mut out);
    out.reverse();
    read(frame, &mut out);
    assert_eq!(out, expected);
    case(name, frame.len(), move || {
        read(black_box(frame), &mut out);
        black_box(out.as_slice());
    })
}

macro_rules! suite {
    ($study:expr,$ownership:literal,$row:ty,$input:expr) => {{
        let rows = $input;
        let json = serde_json::to_vec(rows).unwrap();
        let post = postcard::to_allocvec(rows).unwrap();
        // Keep immutable frames alive through all reader and copy controls.
        let general = General::encode(rows).unwrap();
        let fixed = Fixed::encode(rows).unwrap();
        let compact = Compact::encode(rows).unwrap();
        let columnar = Columnar::encode(rows).unwrap();
        let mut fresh = vec![case("json", json.len(), || {
            serde_json::to_vec(black_box(rows)).unwrap()
        })];
        let mut reuse = vec![buffer("json", json.len(), |out| {
            serde_json::to_writer(out, black_box(rows)).unwrap()
        })];
        assert_eq!(serde_json::from_slice::<Vec<$row>>(&json).unwrap(), rows);
        let mut reads = vec![case("json", json.len(), || {
            serde_json::from_slice::<Vec<$row>>(black_box(&json)).unwrap()
        })];
        let mut refresh = vec![refill("json", &json, rows, |data, out| {
            let mut de = serde_json::Deserializer::from_slice(data);
            Vec::<$row>::deserialize_in_place(&mut de, out).unwrap();
            de.end().unwrap();
        })];
        let read_post = || {
            let (v, tail) = postcard::take_from_bytes::<Vec<$row>>(black_box(&post)).unwrap();
            assert!(tail.is_empty());
            v
        };
        assert_eq!(read_post(), rows);
        fresh.push(case("postcard", post.len(), || {
            postcard::to_allocvec(black_box(rows)).unwrap()
        }));
        let mut scratch = vec![0u8; post.len()];
        assert_eq!(
            postcard::to_slice(rows, &mut scratch).unwrap(),
            post.as_slice()
        );
        reuse.push(case("postcard", post.len(), move || {
            let written = postcard::to_slice(black_box(rows), &mut scratch).unwrap();
            black_box(written);
        }));
        reads.push(case("postcard", post.len(), read_post));
        refresh.push(refill("postcard", &post, rows, |data, out| {
            let mut de = postcard::Deserializer::from_bytes(data);
            Vec::<$row>::deserialize_in_place(&mut de, out).unwrap();
            assert!(de.finalize().unwrap().is_empty());
        }));
        macro_rules! compare {
            ($codec:ident,$label:literal,$packet:ident) => {
                assert_eq!($codec::decode::<$row>(&$packet).unwrap(), rows);
                fresh.push(case($label, $packet.len(), || {
                    $codec::encode(black_box(rows)).unwrap()
                }));
                reuse.push(buffer($label, $packet.len(), |out| {
                    $codec::encode_into(black_box(rows), out).unwrap()
                }));
                refresh.push(refill($label, &$packet, rows, |data, out| {
                    $codec::decode_into::<$row>(data, out).unwrap();
                }));
                reads.push(case($label, $packet.len(), || {
                    $codec::decode::<$row>(black_box(&$packet)).unwrap()
                }));
            };
        }
        compare!(General, "general", general);
        compare!(Compact, "compact", compact);
        compare!(Columnar, "columnar", columnar);
        compare!(Fixed, "fixed", fixed);
        // Diagnostic controls only. Both inputs already have the requested
        // representation, so these timings include no serialization work.
        if $ownership == "borrow" {
            fresh.push(case("copy_frame", general.len(), || {
                black_box(general.as_slice()).to_vec()
            }));
        }
        if $ownership == "owned" {
            reads.push(case("clone_rows", 0, || black_box(rows).to_vec()));
        }
        $study.time(rows.len(), $ownership, "write", fresh);
        $study.time(rows.len(), $ownership, "reuse", reuse);
        $study.time(rows.len(), $ownership, "read", reads);
        $study.time(rows.len(), $ownership, "refresh", refresh);
    }};
}

struct Projected<'a>(&'a [Stored]);
impl Serialize for Projected<'_> {
    fn serialize<S: serde::Serializer>(&self, output: S) -> Result<S::Ok, S::Error> {
        output.collect_seq(projected(self.0))
    }
}

fn streamed(study: &Study, input: &[Stored], rows: &[Item<'_>]) {
    let json = serde_json::to_vec(rows).unwrap();
    let post = postcard::to_allocvec(rows).unwrap();
    assert_eq!(json, serde_json::to_vec(&Projected(input)).unwrap());
    assert_eq!(post, postcard::to_allocvec(&Projected(input)).unwrap());
    let mut cases = vec![
        case("json", json.len(), || {
            serde_json::to_vec(&Projected(black_box(input))).unwrap()
        }),
        case("postcard", post.len(), || {
            postcard::to_allocvec(&Projected(black_box(input))).unwrap()
        }),
    ];
    macro_rules! compare {
        ($name:literal,$codec:ident) => {
            let frame = $codec::encode(rows).unwrap();
            assert_eq!(frame, $codec::encode_iter(projected(input)).unwrap());
            cases.push(case($name, frame.len(), || {
                $codec::encode_iter(projected(black_box(input))).unwrap()
            }));
        };
    }
    compare!("general", General);
    compare!("compact", Compact);
    compare!("fixed", Fixed);
    study.time(rows.len(), "borrow", "stream_write", cases);
}

fn converted(study: &Study, input: &[Stored], rows: &[Item<'_>]) {
    let mut cases = Vec::new();
    macro_rules! bench {
        ($name:literal,$writer:path) => {{
            let expected = $writer(rows).unwrap();
            assert_eq!(expected, $writer(&project(input)).unwrap());
            cases.push(case($name, expected.len(), || {
                let view = project(black_box(input));
                $writer(&view).unwrap()
            }));
        }};
    }
    bench!("json", serde_json::to_vec);
    bench!("postcard", postcard::to_allocvec);
    bench!("general", General::encode);
    bench!("compact", Compact::encode);
    bench!("columnar", Columnar::encode);
    bench!("fixed", Fixed::encode);
    study.time(rows.len(), "borrow", "convert_write", cases);
}

fn measure(study: &Study, n: usize) {
    let input = source(n);
    let rows = project(&input);
    converted(study, &input, &rows);
    streamed(study, &input, &rows);
    let json = serde_json::to_vec(&rows).unwrap();
    let owned: Vec<Owned> = serde_json::from_slice(&json).unwrap();
    suite!(study, "borrow", Item, rows.as_slice());
    suite!(study, "owned", Owned, owned.as_slice());
    updates::measure(study, &owned);
    let inline: Vec<Inline> = serde_json::from_slice(&json).unwrap();
    assert_eq!(serde_json::to_vec(&inline).unwrap(), json);
    suite!(study, "inline", Inline, inline.as_slice());
    let col = Columnar::encode(&rows).unwrap();
    let sum_json = || {
        serde_json::from_slice::<Vec<Quantity>>(black_box(&json))
            .unwrap()
            .iter()
            .map(|q| i64::from(q.quantity))
            .sum::<i64>()
    };
    let sum_column = || {
        Columnar::view::<Item>(black_box(&col))
            .unwrap()
            .column(7)
            .unwrap()
            .values()
            .map(|v| match v {
                Value::I32(n) => i64::from(n),
                _ => unreachable!(),
            })
            .sum::<i64>()
    };
    let post = postcard::to_allocvec(&rows).unwrap();
    let sum_stream = || json_total(black_box(&json), n).unwrap();
    let sum_post = || post_total(black_box(&post), n).unwrap();
    let expected = rows
        .iter()
        .map(|item| i64::from(item.quantity))
        .sum::<i64>();
    for result in [sum_json(), sum_stream(), sum_post(), sum_column()] {
        assert_eq!(result, expected);
    }
    study.time(
        n,
        "scan",
        "quantity",
        vec![
            case("json", json.len(), sum_json),
            case("json_stream", json.len(), sum_stream),
            case("postcard", post.len(), sum_post),
            case("columnar", col.len(), sum_column),
        ],
    );
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert!(
        args.iter()
            .all(|s| matches!(s.as_str(), "--quick" | "--sweep" | "--raw")),
        "use --quick, --sweep or --raw"
    );
    let quick = args.iter().any(|s| s == "--quick");
    let sweep = args.iter().any(|s| s == "--sweep");
    assert!(!(quick && sweep), "choose --sweep or --quick");
    let study = Study::new(quick, args.iter().any(|s| s == "--raw"));
    if sweep {
        updates::sweep(&study);
    } else if quick {
        measure(&study, 200)
    } else {
        for n in [1, 16, 200, 4096] {
            measure(&study, n)
        }
    }
}

#[test]
fn all_batch_paths_agree_on_a_small_page() {
    // Exercise every setup assertion in normal CI without an optimized link.
    measure(&Study::new(true, false), 16);
}

#[test]
fn projections_require_complete_sequences() {
    let input = source(16);
    let rows = project(&input);
    let mut post = postcard::to_allocvec(&rows).unwrap();
    let mut json = serde_json::to_vec(&rows).unwrap();
    let expected = (0..16_i64).map(|n| n - 100).sum::<i64>();
    assert_eq!(post_total(&post, 16).unwrap(), expected);
    assert_eq!(json_total(&json, 16).unwrap(), expected);
    assert!(post_total(&post, 15).is_err());
    assert!(json_total(&json, 15).is_err());
    assert!(post_total(&post[..post.len() - 1], 16).is_err());
    assert!(json_total(&json[..json.len() - 1], 16).is_err());
    post.push(0);
    json.extend_from_slice(b"{}");
    assert!(post_total(&post, 16).is_err());
    assert!(json_total(&json, 16).is_err());
    assert!(json_total(br#"[{"quantity":null}]"#, 1).is_err());
    assert!(json_total(br#"[{"amount":10}]"#, 1).is_err());
}
