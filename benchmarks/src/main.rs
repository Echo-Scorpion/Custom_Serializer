//! Timing is kept out of correctness tests. Use the release profile.
use custom_serializer::{Columnar, Compact, Fixed, General, Record, Value};
use serde::{Deserialize, Serialize};
use std::{hint::black_box, time::Instant};

macro_rules! item {
    ($name:ident $(<$lt:lifetime>)?, $text:ty) => {
        #[derive(Debug,Clone,PartialEq,Record,Serialize,Deserialize)]
        #[record(id=55,version=1)]
        struct $name $(<$lt>)? {
            #[field(id=1,max_len=16)] code:$text,
            #[field(id=2,max_len=48)] description:$text,
            #[field(id=3,max_len=16)] category:$text,
            #[field(id=4,max_len=8)] location:$text,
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
item!(Item<'a>, &'a str);
item!(Owned, String);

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
        let mut fresh = vec![case("json", json.len(), || {
            serde_json::to_vec(black_box(rows)).unwrap()
        })];
        let mut reuse = vec![buffer("json", json.len(), |out| {
            serde_json::to_writer(out, black_box(rows)).unwrap()
        })];
        // Keep immutable frame storage alive until all readers are dropped.
        let general = General::encode(rows).unwrap();
        let fixed = Fixed::encode(rows).unwrap();
        let compact = Compact::encode(rows).unwrap();
        let columnar = Columnar::encode(rows).unwrap();
        assert_eq!(serde_json::from_slice::<Vec<$row>>(&json).unwrap(), rows);
        let mut reads = vec![case("json", json.len(), || {
            serde_json::from_slice::<Vec<$row>>(black_box(&json)).unwrap()
        })];
        let mut refresh = vec![refill("json", &json, rows, |data, out| {
            let mut de = serde_json::Deserializer::from_slice(data);
            Vec::<$row>::deserialize_in_place(&mut de, out).unwrap();
            de.end().unwrap();
        })];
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
        $study.time(rows.len(), $ownership, "write", fresh);
        $study.time(rows.len(), $ownership, "reuse", reuse);
        $study.time(rows.len(), $ownership, "read", reads);
        $study.time(rows.len(), $ownership, "refresh", refresh);
    }};
}
fn measure(study: &Study, n: usize) {
    let codes: Vec<_> = (0..n).map(|i| format!("{i:08}")).collect();
    let rows: Vec<_> = codes
        .iter()
        .enumerate()
        .map(|(i, s)| Item {
            code: s,
            description: ["Nut", "Ø 6 mm socket", "Blue spare part", "Packing crate"][i % 4],
            location: ["A1", "B88", "R-9"][i % 3],
            category: if i % 5 == 0 { "tool" } else { "stock" },
            on_hand: (i % 42) as f64 * 0.125,
            ordered: (i % 9 != 0).then_some(i as f64 * 0.25),
            quantity: (i % 201) as i32 - 100,
            reserved: i as f64 * 1.25,
            secondary: 0.,
            lead_days: (i % 30) as u16,
            received: (i % 800) as u32,
            allocated: (i % 202) as u32,
            open: (i % 31) as f64 * 0.25,
            active: i % 3 == 2,
            revision: i as u64 + 7654,
        })
        .collect();
    let json = serde_json::to_vec(&rows).unwrap();
    let owned: Vec<Owned> = serde_json::from_slice(&json).unwrap();
    suite!(study, "borrow", Item, rows.as_slice());
    suite!(study, "owned", Owned, owned.as_slice());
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
    if study.quick {
        measure(&study, 200)
    } else {
        for n in [1, 16, 200, 4096] {
            measure(&study, n)
        }
    }
}
