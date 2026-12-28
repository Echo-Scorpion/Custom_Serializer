//! Matched repeated reads from an immutable, already-authorized batch.
//! This JSON index is a benchmark control over the generated compact array.
mod columns;
mod shared;
mod validation;
use custom_serializer::{Compact, General};
use shared::{case, project, source, Item, Study};
use std::{hint::black_box, ops::Range};

struct JsonIndex<'a> {
    input: &'a [u8],
    ends: Vec<u32>,
}

fn walk<'a>(input: &'a [u8], mut record_end: impl FnMut(u32)) -> Item<'a> {
    // The fixture has at least one row and no whitespace between objects.
    // Use the real parser to find each boundary, including quoted text.
    assert_eq!(input[0], b'[');
    let mut pos = 1;
    loop {
        let mut parser = serde_json::Deserializer::from_slice(&input[pos..]).into_iter::<Item>();
        let row = parser.next().unwrap().unwrap();
        pos += parser.byte_offset();
        record_end(u32::try_from(pos).unwrap());
        if input[pos] == b']' {
            assert_eq!(pos + 1, input.len());
            return row;
        }
        assert_eq!(input[pos], b',');
        pos += 1;
    }
}

impl<'a> JsonIndex<'a> {
    fn open(input: &'a [u8], n: usize) -> Self {
        // Give JSON the exact row count for reservation, even though this
        // compact array has no count header of its own.
        let mut ends = Vec::with_capacity(n);
        walk(input, |end| ends.push(end));
        assert_eq!(ends.len(), n);
        Self { input, ends }
    }
    fn span(&self, r: Range<usize>) -> &'a [u8] {
        let begin = if r.start == 0 {
            1
        } else {
            self.ends[r.start - 1] as usize + 1
        };
        &self.input[begin..self.ends[r.end - 1] as usize]
    }
    fn get(&self, i: usize) -> Item<'a> {
        serde_json::from_slice(self.span(i..i + 1)).unwrap()
    }
    fn page(&self, r: Range<usize>, out: &mut Vec<u8>) {
        out.clear();
        out.push(b'[');
        out.extend_from_slice(self.span(r));
        out.push(b']');
    }
}

fn positions(n: usize) -> impl FnMut() -> usize {
    let mut i = 0;
    move || {
        i = (i + 37) % n;
        black_box(i)
    }
}

fn measure(study: &Study, n: usize) {
    let input = source(n);
    let rows = project(&input);
    let page = n.saturating_sub(16)..n;
    let json = serde_json::to_vec(&rows).unwrap();
    let bytes = json.as_slice();
    let j = JsonIndex::open(bytes, n);
    let general = General::encode(&rows).unwrap();
    let compact = Compact::encode(&rows).unwrap();
    let general_index = General::index::<Item>(&general).unwrap();
    let compact_index = Compact::index::<Item>(&compact).unwrap();
    // The same range must also be usable by clients with independent storage.
    let extracted = general_index.copy_range(page.clone()).unwrap();
    let owned = General::decode::<shared::Owned>(&extracted).unwrap();
    let inline = General::decode::<shared::Inline>(&extracted).unwrap();
    assert_eq!(General::encode(&owned).unwrap(), extracted);
    assert_eq!(General::encode(&inline).unwrap(), extracted);
    let last = rows.last().unwrap();
    assert_eq!(walk(bytes, |_| {}), *last);
    assert_eq!(serde_json::from_slice::<Vec<Item>>(bytes).unwrap(), rows);
    for (i, expected) in rows.iter().enumerate() {
        assert_eq!(j.get(i), *expected);
    }
    let mut cached = positions(n);
    let mut next = positions(n);
    let mut build = vec![case("json", bytes.len(), || {
        JsonIndex::open(black_box(bytes), n)
    })];
    let mut vector = vec![case("json", bytes.len(), || {
        serde_json::from_slice::<Vec<Item>>(black_box(bytes)).unwrap()
    })];
    let mut scan = vec![case("json", bytes.len(), || walk(black_box(bytes), |_| {}))];
    let mut lookup = vec![
        case("json", bytes.len(), || j.get(next())),
        case("decoded", std::mem::size_of_val(rows.as_slice()), || {
            black_box(&rows)[cached()].clone()
        }),
    ];
    let wanted = serde_json::to_vec(&rows[page.clone()]).unwrap();
    let mut copied = Vec::with_capacity(wanted.len());
    let mut serialized = Vec::with_capacity(wanted.len());
    j.page(page.clone(), &mut copied);
    assert_eq!(copied, wanted);
    let mut copy = vec![case("json", wanted.len(), || {
        j.page(black_box(page.clone()), &mut copied);
        black_box(copied.as_slice());
    })];
    let mut write = vec![case("json", wanted.len(), || {
        serialized.clear();
        serde_json::to_writer(&mut serialized, black_box(&rows[page.clone()])).unwrap();
        black_box(serialized.as_slice());
    })];

    macro_rules! add {
        ($name:literal,$codec:ident,$frame:ident,$index:ident) => {
            let raw = $frame.as_slice();
            let index = &$index;
            assert_eq!($codec::decode::<Item>(raw).unwrap(), rows);
            assert_eq!(
                custom_serializer::rows::<Item>(raw)
                    .unwrap()
                    .last()
                    .unwrap()
                    .unwrap(),
                *last
            );
            for (i, expected) in rows.iter().enumerate() {
                assert_eq!(index.get(i).unwrap().unwrap(), *expected);
            }
            let wanted = $codec::encode(&rows[page.clone()]).unwrap();
            assert_eq!(index.copy_range(page.clone()).unwrap(), wanted);
            build.push(case($name, raw.len(), move || {
                $codec::index::<Item>(black_box(raw)).unwrap()
            }));
            vector.push(case($name, raw.len(), move || {
                $codec::decode::<Item>(black_box(raw)).unwrap()
            }));
            scan.push(case($name, raw.len(), move || {
                custom_serializer::rows::<Item>(black_box(raw))
                    .unwrap()
                    .last()
                    .unwrap()
                    .unwrap()
            }));
            let mut next = positions(n);
            lookup.push(case($name, raw.len(), move || {
                index.get(next()).unwrap().unwrap()
            }));
            let mut out = Vec::with_capacity(wanted.len());
            let range = &page;
            copy.push(case($name, wanted.len(), move || {
                index
                    .copy_range_into(black_box(range.clone()), &mut out)
                    .unwrap();
                black_box(out.as_slice());
            }));
            let mut fresh = Vec::with_capacity(wanted.len());
            let items = &rows;
            write.push(case($name, wanted.len(), move || {
                $codec::encode_into(black_box(&items[range.clone()]), &mut fresh).unwrap();
                black_box(fresh.as_slice());
            }));
        };
    }
    add!("general", General, general, general_index);
    add!("compact", Compact, compact, compact_index);
    for (op, cases) in [
        ("build", build),
        ("vector", vector),
        ("scan", scan),
        ("lookup", lookup),
        ("page", copy),
        ("serialize_page", write),
    ] {
        study.time(n, "index", op, cases);
    }
}

fn main() {
    let raw = std::env::args().skip(1).any(|s| s == "--raw");
    let study = Study::new(false, raw);
    if std::env::args().skip(1).any(|s| s == "--columns") {
        for n in [1, 16, 200, 500, 4096] {
            columns::run(&study, n);
        }
        return;
    }
    if std::env::args().skip(1).any(|s| s == "--validation") {
        for n in [1, 200, 500, 4096] {
            validation::run(&study, n);
        }
        return;
    }
    for n in [1, 16, 200, 4096] {
        measure(&study, n);
    }
}

#[test]
fn checked_indices_and_decoded_rows_agree() {
    for n in [1, 16, 200] {
        measure(&Study::new(true, false), n);
    }
}
