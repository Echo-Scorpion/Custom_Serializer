//! Preparing, selecting and replacing rows with equally prepared controls.
//! All frames are compared to the corresponding ordinary writer before timing.
mod approval;
mod exclusive;
mod revisions;
mod shared;
mod transport;

use custom_serializer::{Compact, General, PreparedBatch};
use shared::{case, project, source, Item, Study};
use std::{hint::black_box, ops::Range};

#[derive(Clone, Copy)]
enum Format {
    Json,
    Postcard,
    General,
    Compact,
}
const FORMATS: [Format; 4] = [
    Format::Json,
    Format::Postcard,
    Format::General,
    Format::Compact,
];

impl Format {
    fn name(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Postcard => "postcard",
            Self::General => "general",
            Self::Compact => "compact",
        }
    }

    fn encode(self, rows: &[Item<'_>]) -> Vec<u8> {
        match self {
            Self::Json => serde_json::to_vec(rows).unwrap(),
            Self::Postcard => postcard::to_allocvec(rows).unwrap(),
            Self::General => General::encode(rows).unwrap(),
            Self::Compact => Compact::encode(rows).unwrap(),
        }
    }

    fn write(self, rows: &[Item<'_>], out: &mut Vec<u8>) {
        match self {
            Self::Json => {
                out.clear();
                serde_json::to_writer(out, rows).unwrap();
            }
            Self::Postcard => {
                // Give this control an exactly sized, initialized destination.
                let written = postcard::to_slice(rows, out).unwrap();
                black_box(written);
            }
            Self::General => General::encode_into(rows, out).unwrap(),
            Self::Compact => Compact::encode_into(rows, out).unwrap(),
        }
    }

    fn prepare(self, rows: &[Item<'_>]) -> Batch {
        match self {
            Self::General => Batch::Wire(General::prepare(rows).unwrap()),
            Self::Compact => Batch::Wire(Compact::prepare(rows).unwrap()),
            Self::Json | Self::Postcard => {
                let json = matches!(self, Self::Json);
                let mut body = Vec::with_capacity(rows.len() * if json { 256 } else { 96 });
                let mut ends = Vec::with_capacity(rows.len() + 1);
                ends.push(0);
                for row in rows {
                    if json {
                        serde_json::to_writer(&mut body, row).unwrap();
                        body.push(b',');
                    } else {
                        body = postcard::to_extend(row, body).unwrap();
                    }
                    ends.push(u32::try_from(body.len()).unwrap());
                }
                Batch::Control(Parts { body, ends, json })
            }
        }
    }
}

// The two control producers also concatenate whole encoded records, coalesce
// runs and retain u32 offsets. No JSON parsing, quoting or scalar conversion
// takes place in a control selection.
struct Parts {
    body: Vec<u8>,
    ends: Vec<u32>,
    json: bool,
}
impl Parts {
    fn bytes(&self, range: Range<usize>) -> &[u8] {
        &self.body[self.ends[range.start] as usize..self.ends[range.end] as usize]
    }
    fn select(&self, positions: &[usize], out: &mut Vec<u8>) {
        out.clear();
        self.append_selection(positions, out);
    }
    fn append_selection(&self, positions: &[usize], out: &mut Vec<u8>) {
        if self.json {
            out.push(b'[');
        } else {
            *out = postcard::to_extend(&positions.len(), std::mem::take(out)).unwrap();
        }
        let mut rest = positions;
        while let Some((&first, tail)) = rest.split_first() {
            let mut end = first + 1;
            rest = tail;
            while rest.first() == Some(&end) {
                rest = &rest[1..];
                end += 1;
            }
            out.extend_from_slice(self.bytes(first..end));
        }
        if self.json {
            if !positions.is_empty() {
                out.pop();
            }
            out.push(b']');
        }
    }
    fn append(&mut self, other: &Self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let start = other.ends[range.start];
        let at = *self.ends.last().unwrap();
        self.body.extend_from_slice(other.bytes(range.clone()));
        let offsets = &other.ends[range.start + 1..=range.end];
        if start == at {
            self.ends.extend_from_slice(offsets);
        } else {
            self.ends
                .extend(offsets.iter().map(|end| at + (*end - start)));
        }
    }
    fn replaced(&self, positions: &[usize], patch: &Self) -> Self {
        assert_eq!(positions.len() + 1, patch.ends.len());
        let mut result = Self {
            body: Vec::with_capacity(self.body.len() + patch.body.len()),
            ends: Vec::with_capacity(self.ends.len()),
            json: self.json,
        };
        result.ends.push(0);
        let mut first = 0;
        for (j, &i) in positions.iter().enumerate() {
            assert!(first <= i && i < self.ends.len() - 1);
            result.append(self, first..i);
            result.append(patch, j..j + 1);
            first = i + 1;
        }
        result.append(self, first..self.ends.len() - 1);
        result
    }
}

enum Batch {
    Wire(PreparedBatch),
    Control(Parts),
}

impl Batch {
    fn select(&self, positions: &[usize], out: &mut Vec<u8>) {
        match self {
            Self::Wire(batch) => batch.copy_selected_into(positions, out).unwrap(),
            Self::Control(parts) => parts.select(positions, out),
        }
    }

    fn replaced(&self, positions: &[usize], patch: &Self) -> Self {
        match (self, patch) {
            (Self::Wire(base), Self::Wire(values)) => {
                Self::Wire(base.replaced(positions, values).unwrap())
            }
            (Self::Control(base), Self::Control(values)) => {
                Self::Control(base.replaced(positions, values))
            }
            _ => unreachable!(),
        }
    }
}

fn exercise(study: &Study, n: usize) {
    let input = source(n);
    let rows = project(&input);
    let sorted = (0..n).collect::<Vec<_>>();
    let mut shuffled = sorted.clone();
    let mut seed = 95771u32;
    for i in (1..n).rev() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        shuffled.swap(i, seed as usize % (i + 1));
    }
    let repeated = (0..n).map(|i| shuffled[i / 2]).collect::<Vec<_>>();
    let batches = FORMATS.map(|fmt| fmt.prepare(&rows));
    let mut capture = Vec::new();
    for fmt in FORMATS {
        let bytes = fmt.encode(&rows).len();
        let rows = &rows;
        capture.push(case(fmt.name(), bytes, move || {
            fmt.prepare(black_box(rows))
        }));
    }
    study.time(n, "pages", "capture", capture);

    for (order, positions) in [
        ("sorted", &sorted),
        ("shuffled", &shuffled),
        ("repeated", &repeated),
    ] {
        let selected = positions
            .iter()
            .map(|&i| rows[i].clone())
            .collect::<Vec<_>>();
        let mut fresh = Vec::new();
        let mut reused = Vec::new();
        for (fmt, batch) in FORMATS.into_iter().zip(&batches) {
            let selected = &selected;
            let expected = fmt.encode(selected);
            let size = expected.len();
            let mut out = vec![0; size];
            fmt.write(selected, &mut out);
            assert_eq!(out, expected);
            fresh.push(case(fmt.name(), size, move || {
                fmt.write(black_box(selected), &mut out);
                black_box(&out);
            }));
            let mut page = Vec::with_capacity(size);
            batch.select(positions, &mut page);
            assert_eq!(page, expected);
            // The selection must remain interchangeable with other ownership
            // models of the same schema. These reads are outside the timer.
            if let Format::General = fmt {
                let owned = General::decode::<shared::Owned>(&page).unwrap();
                let inline = General::decode::<shared::Inline>(&page).unwrap();
                assert_eq!(General::encode(&owned).unwrap(), expected);
                assert_eq!(General::encode(&inline).unwrap(), expected);
            }
            reused.push(case(fmt.name(), size, move || {
                batch.select(black_box(positions), &mut page);
                black_box(&page);
            }));
        }
        study.time(n, "pages", &format!("fresh_{order}"), fresh);
        study.time(n, "pages", &format!("select_{order}"), reused);
    }

    for (fraction, step) in [("sparse", 100), ("tenth", 10), ("all", 1)] {
        if n == 1 && step != 1 {
            continue;
        }
        let positions = (0..n).step_by(step).collect::<Vec<_>>();
        let mut updated = rows.clone();
        for &i in &positions {
            updated[i].secondary += 1.25;
        }
        let partial = positions
            .iter()
            .map(|&i| updated[i].clone())
            .collect::<Vec<_>>();
        let mut rebuild = Vec::new();
        let mut patch = Vec::new();
        for (fmt, base) in FORMATS.into_iter().zip(&batches) {
            let expected = fmt.encode(&updated);
            let size = expected.len();
            let mut bytes = Vec::new();
            let updated = &updated;
            fmt.prepare(updated).select(&sorted, &mut bytes);
            assert_eq!(bytes, expected);
            rebuild.push(case(fmt.name(), size, move || {
                fmt.prepare(black_box(updated))
            }));
            let positions = &positions;
            let partial = &partial;
            let replace =
                move || base.replaced(black_box(positions), &fmt.prepare(black_box(partial)));
            replace().select(&sorted, &mut bytes);
            assert_eq!(bytes, expected);
            base.select(&sorted, &mut bytes);
            assert_eq!(bytes, fmt.encode(&rows));
            patch.push(case(fmt.name(), size, replace));
        }
        study.time(n, "pages", &format!("rebuild_{fraction}"), rebuild);
        study.time(n, "pages", &format!("replace_{fraction}"), patch);
    }
}

fn main() {
    let raw = std::env::args().skip(1).any(|s| s == "--raw");
    let changes = std::env::args().skip(1).any(|s| s == "--revisions");
    let exclusive = std::env::args().skip(1).any(|s| s == "--exclusive");
    let transport = std::env::args().skip(1).any(|s| s == "--transport");
    let study = Study::new(false, raw);
    if std::env::args().skip(1).any(|s| s == "--approval") {
        for n in [1, 16, 200, 500, 4096] {
            approval::exercise(&study, n);
        }
        return;
    }
    for n in [1, 200, 500, 4096] {
        if transport {
            transport::exercise(&study, n);
        } else if exclusive {
            exclusive::exercise(&study, n);
        } else if changes {
            revisions::exercise(&study, n);
        } else {
            exercise(&study, n);
        }
    }
}

#[test]
fn prepared_deltas_match_fresh_packets_and_advance_the_expected_rows() {
    for n in [1, 200, 500] {
        revisions::exercise(&shared::Study::new(true, false), n);
    }
}

#[test]
fn every_route_matches_the_ordinary_encoder() {
    for n in [1, 200, 500] {
        exercise(&shared::Study::new(true, false), n);
    }
}
