//! Timing is kept out of correctness tests. Use the release profile.
#[cfg(test)]
mod serde_tests;
mod updates;
use custom_serializer::{BoundedText, Columnar, Compact, Fixed, General, Record, Value};
use serde::{Deserialize, Serialize};
use std::{hint::black_box, time::Instant};

macro_rules! item {
    ($name:ident $(<$lt:lifetime>)?, $code:ty, $description:ty, $category:ty, $location:ty) => {
        #[derive(Debug,Clone,PartialEq,Record,Serialize,Deserialize)]
        #[record(id=55,version=1)]
        struct $name $(<$lt>)? {
            #[field(id=1,max_len=16)] code:$code,
            #[field(id=2,max_len=48)] description:$description,
            #[field(id=3,max_len=16)] category:$category,
            #[field(id=4,max_len=8)] location:$location,
            #[field(id=5)] on_hand:f64,
            #[field(id=6)] ordered:Option<f64>,
            #[field(id=7)] quantity:i32,
            #[field(id=8)] reserved:f64,
            #[field(id=9)] secondary:f64,
            #[field(id=10)] lead_days:u16,
            #[field(id=11)] received:u32,
            #[field(id=12)] allocated:u32,
            #[field(id=13)] open:f64,
            #[field(id=14)] active:bool,
            #[field(id=15)] revision:u64,
        }
    };
}
item!(Item<'a>, &'a str, &'a str, &'a str, &'a str);
item!(Owned, String, String, String, String);
item!(
    Inline,
    BoundedText<16>,
    BoundedText<48>,
    BoundedText<16>,
    BoundedText<8>
);

#[derive(Deserialize)]
struct Quantity {
    quantity: i32,
}

struct Timed<'a> {
    name: &'static str,
    bytes: usize,
    run: Box<dyn FnMut() + 'a>,
    ns: Vec<u64>,
}
fn case<'a, T>(name: &'static str, bytes: usize, mut run: impl FnMut() -> T + 'a) -> Timed<'a> {
    Timed {
        name,
        bytes,
        run: Box::new(move || {
            drop(black_box(run()));
        }),
        ns: Vec::new(),
    }
}

struct Study {
    quick: bool,
    trial: usize,
    raw: bool,
}
impl Study {
    fn time(&self, count: usize, ownership: &str, op: &str, mut cases: Vec<Timed<'_>>) {
        let batch = match count {
            0..=1 => 96,
            2..=16 => 8,
            _ => 1,
        };
        let rounds = if self.quick {
            11
        } else if count > 500 {
            51
        } else {
            101
        };
        let length = cases.len();
        for r in 0..rounds + 6 {
            let start = r + self.trial * 3;
            for j in 0..length {
                let idx = (start / 2 + if start % 2 == 0 { j } else { length - 1 - j }) % length;
                let sample = &mut cases[idx];
                let begin = Instant::now();
                for _ in 0..batch {
                    (sample.run)()
                }
                let ns = begin.elapsed().as_nanos() as u64;
                if r >= 6 {
                    sample.ns.push(ns)
                }
            }
        }
        let mut reference = 0.0;
        for (i, mut c) in cases.into_iter().enumerate() {
            if self.raw {
                for (iteration, x) in c.ns.iter().enumerate() {
                    println!(
                        "{},{ownership},{count},{op},{},{},{batch},{iteration},{x}",
                        self.trial, c.name, c.bytes
                    )
                }
            } else {
                c.ns.sort_unstable();
                let median = c.ns[rounds / 2] as f64 / batch as f64;
                let p95 = c.ns[(95 * rounds).div_ceil(100) - 1] as f64 / batch as f64;
                if i == 0 {
                    reference = median
                }
                println!(
                    "{ownership},{count},{op},{},{},{median:.2},{p95:.2},{:.3}",
                    c.name,
                    c.bytes,
                    reference / median
                );
            }
        }
    }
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
// A storage-facing model. Conversion borrows text, checks scaled integer
// quantities and materializes the actual row array inside each timed call.
struct Stored {
    code: String,
    description: String,
    location: String,
    category: String,
    on_hand_eighths: i64,
    ordered_quarters: Option<i64>,
    quantity: i64,
    reserved_quarters: i64,
    secondary_quarters: i64,
    lead_days: u32,
    received: u32,
    allocated: u32,
    open_quarters: i64,
    active: bool,
    revision: u64,
}

fn source(n: usize) -> Vec<Stored> {
    (0..n)
        .map(|i| Stored {
            code: format!("{i:08}"),
            description: ["Nut", "Ø 6 mm socket", "Blue spare part", "Packing crate"][i % 4]
                .to_owned(),
            location: ["A1", "B88", "R-9"][i % 3].to_owned(),
            category: if i % 5 == 0 { "tool" } else { "stock" }.to_owned(),
            on_hand_eighths: (i % 42) as i64,
            ordered_quarters: (i % 9 != 0).then_some(i as i64),
            quantity: (i % 201) as i64 - 100,
            reserved_quarters: i as i64 * 5,
            secondary_quarters: 0,
            lead_days: (i % 30) as u32,
            received: (i % 800) as u32,
            allocated: (i % 202) as u32,
            open_quarters: (i % 31) as i64,
            active: i % 3 == 2,
            revision: i as u64 + 7654,
        })
        .collect()
}

fn make_item(s: &Stored) -> Item<'_> {
    Item {
        code: &s.code,
        description: &s.description,
        location: &s.location,
        category: &s.category,
        on_hand: s.on_hand_eighths as f64 * 0.125,
        ordered: s.ordered_quarters.map(|v| v as f64 * 0.25),
        quantity: i32::try_from(s.quantity).unwrap(),
        reserved: s.reserved_quarters as f64 * 0.25,
        secondary: s.secondary_quarters as f64 * 0.25,
        lead_days: u16::try_from(s.lead_days).unwrap(),
        received: s.received,
        allocated: s.allocated,
        open: s.open_quarters as f64 * 0.25,
        active: s.active,
        revision: s.revision,
    }
}

fn projected(input: &[Stored]) -> impl ExactSizeIterator<Item = Item<'_>> {
    input.iter().map(make_item)
}

#[inline(never)]
fn project(input: &[Stored]) -> Vec<Item<'_>> {
    projected(input).collect()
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
    assert_eq!(sum_json(), sum_column());
    study.time(
        n,
        "scan",
        "quantity",
        vec![
            case("json", json.len(), sum_json),
            case("columnar", col.len(), sum_column),
        ],
    );
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let study = Study {
        quick: args.iter().any(|s| s == "--quick"),
        trial: std::env::var("SERIALIZER_TRIAL")
            .unwrap_or_else(|_| "1".into())
            .parse()
            .unwrap(),
        raw: args.iter().any(|s| s == "--raw"),
    };
    if study.raw {
        println!("trial,ownership,rows,operation,codec,bytes,batch,iteration,ns")
    } else {
        println!("ownership,rows,operation,codec,bytes,median_ns,p95_ns,speedup")
    }
    if args.iter().any(|s| s == "--sweep") {
        assert!(!study.quick, "choose either --quick or --sweep");
        updates::sweep(&study);
    } else if study.quick {
        measure(&study, 200)
    } else {
        for n in [1, 16, 200, 4096] {
            measure(&study, n)
        }
    }
}

#[test]
fn all_benchmark_paths_agree_on_a_small_batch() {
    // Exercise every setup assertion in normal CI without an optimized link.
    // Test mode makes no claims about the printed timings.
    measure(
        &Study {
            quick: true,
            trial: 1,
            raw: false,
        },
        16,
    );
}
