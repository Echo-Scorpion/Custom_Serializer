//! The same records, clock and sample order across benchmark executables.
use custom_serializer::{BoundedText, Record};
use serde::{Deserialize, Serialize};
use std::{hint::black_box, time::Instant};

macro_rules! item {
    ($name:ident $(<$lt:lifetime>)?, $code:ty, $description:ty, $category:ty, $location:ty) => {
        #[derive(Debug,Clone,PartialEq,Record,Serialize,Deserialize)]
        #[record(id=55,version=1)]
        pub(super) struct $name $(<$lt>)? {
            #[field(id=1,max_len=16)] code:$code,
            #[field(id=2,max_len=48)] pub(super) description:$description,
            #[field(id=3,max_len=16)] category:$category,
            #[field(id=4,max_len=8)] location:$location,
            #[field(id=5)] on_hand:f64,
            #[field(id=6)] ordered:Option<f64>,
            #[field(id=7)] pub(super) quantity:i32,
            #[field(id=8)] reserved:f64,
            #[field(id=9)] pub(super) secondary:f64,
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

pub(super) struct Timed<'a> {
    name: &'static str,
    bytes: usize,
    run: Box<dyn FnMut() + 'a>,
    ns: Vec<u64>,
}
pub(super) fn case<'a, T>(
    name: &'static str,
    bytes: usize,
    mut run: impl FnMut() -> T + 'a,
) -> Timed<'a> {
    Timed {
        name,
        bytes,
        run: Box::new(move || {
            drop(black_box(run()));
        }),
        ns: Vec::new(),
    }
}

pub(super) struct Study {
    pub(super) quick: bool,
    pub(super) trial: usize,
    raw: bool,
}
impl Study {
    pub(super) fn new(quick: bool, raw: bool) -> Self {
        let trial = std::env::var("SERIALIZER_TRIAL")
            .unwrap_or_else(|_| "1".into())
            .parse()
            .unwrap();
        if raw {
            println!("trial,ownership,rows,operation,codec,bytes,batch,iteration,ns")
        } else {
            println!("ownership,rows,operation,codec,bytes,median_ns,p95_ns,speedup")
        }
        Self { quick, trial, raw }
    }

    pub(super) fn time(&self, count: usize, ownership: &str, op: &str, mut cases: Vec<Timed<'_>>) {
        let batch = match count {
            _ if ownership == "transport" => 1,
            // The tail of an average of 96 calls differs from a single-call tail.
            // Keep write, scan and adjust on the same clock for each edit count.
            2.. if ownership == "approval" && op.ends_with("_4") => 24,
            2.. if ownership == "approval" && (op.ends_with("_0") || op.ends_with("_1")) => 96,
            2.. if ownership == "validation" && op == "ledger" => 32,
            2..=500 if ownership == "validation" => 8,
            _ if ownership == "exclusive" && op.contains("_sparse_") => 8,
            _ if ownership == "exclusive" && op.contains("_tenth_") => 4,
            _ if ownership == "revisions" && op.ends_with("_none") => 96,
            _ if ownership == "revisions" && op.ends_with("_sparse") => 16,
            _ if ownership == "revisions" && op.ends_with("_tenth") => 8,
            _ if ownership == "index" && matches!(op, "lookup" | "page" | "serialize_page") => 96,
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

// A storage-facing model. Conversion borrows text, checks scaled integer
// quantities and materializes the actual row array inside each timed call.
pub(super) struct Stored {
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

pub(super) fn source(n: usize) -> Vec<Stored> {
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

pub(super) fn projected(input: &[Stored]) -> impl ExactSizeIterator<Item = Item<'_>> {
    input.iter().map(make_item)
}

#[inline(never)]
pub(super) fn project(input: &[Stored]) -> Vec<Item<'_>> {
    projected(input).collect()
}
