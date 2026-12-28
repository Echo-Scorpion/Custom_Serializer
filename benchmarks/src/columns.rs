//! Compare writers at two producer boundaries. Every path reuses its
//! destination. Only the rows group pays for gathering typed slices.
use crate::shared::{case, Study, Timed};
use custom_serializer::{ColumnData, ColumnInput, Columnar, General, Limits, Record, Template};
use serde::{Deserialize, Serialize};
use std::hint::black_box;

trait Gather<R, const N: usize>: Default + Serialize {
    fn load(&mut self, rows: &[R]);
    fn columns(&self) -> [ColumnInput<'_>; N];
}

fn reset<T>(values: &mut Vec<T>, n: usize) {
    values.clear();
    values.reserve(n);
}

#[derive(Record, Serialize, Deserialize, Debug, PartialEq)]
#[record(id = 64, version = 1)]
struct Key<'a> {
    #[field(id = 1, max_len = 16)]
    sku: &'a str,
}

#[derive(Default, Serialize, Deserialize, Debug, PartialEq)]
struct Keys<'a> {
    #[serde(borrow)]
    sku: Vec<&'a str>,
}

impl<'a> Gather<Key<'a>, 1> for Keys<'a> {
    fn load(&mut self, rows: &[Key<'a>]) {
        self.sku.clear();
        self.sku.extend(rows.iter().map(|r| r.sku));
    }
    fn columns(&self) -> [ColumnInput<'_>; 1] {
        [ColumnInput::new(1, ColumnData::Text(&self.sku))]
    }
}

#[derive(Record, Serialize, Deserialize, Debug, PartialEq)]
#[record(id = 65, version = 1)]
struct Line {
    #[field(id = 1)]
    account: u32,
    #[field(id = 2)]
    period: u16,
    #[field(id = 3, tag = 100)]
    debit: u64,
    #[field(id = 4, tag = 100)]
    credit: u64,
    #[field(id = 5, tag = 100)]
    balance: i64,
    #[field(id = 6)]
    sequence: u32,
}

#[derive(Default, Serialize, Deserialize, Debug, PartialEq)]
struct Ledger {
    account: Vec<u32>,
    period: Vec<u16>,
    debit: Vec<u64>,
    credit: Vec<u64>,
    balance: Vec<i64>,
    sequence: Vec<u32>,
}

impl Gather<Line, 6> for Ledger {
    fn load(&mut self, rows: &[Line]) {
        let n = rows.len();
        reset(&mut self.account, n);
        reset(&mut self.period, n);
        reset(&mut self.debit, n);
        reset(&mut self.credit, n);
        reset(&mut self.balance, n);
        reset(&mut self.sequence, n);
        for row in rows {
            self.account.push(row.account);
            self.period.push(row.period);
            self.debit.push(row.debit);
            self.credit.push(row.credit);
            self.balance.push(row.balance);
            self.sequence.push(row.sequence);
        }
    }
    fn columns(&self) -> [ColumnInput<'_>; 6] {
        [
            ColumnInput::new(1, ColumnData::U32(&self.account)),
            ColumnInput::new(2, ColumnData::U16(&self.period)),
            ColumnInput::new(3, ColumnData::U64(&self.debit)),
            ColumnInput::new(4, ColumnData::U64(&self.credit)),
            ColumnInput::new(5, ColumnData::I64(&self.balance)),
            ColumnInput::new(6, ColumnData::U32(&self.sequence)),
        ]
    }
}

#[derive(Record, Serialize, Deserialize, Debug, PartialEq)]
#[record(id = 66, version = 1)]
struct Item<'a> {
    #[field(id = 1, max_len = 16)]
    sku: &'a str,
    #[field(id = 2, max_len = 48)]
    description: &'a str,
    #[field(id = 3)]
    available: f64,
    #[field(id = 4)]
    bin: Option<u32>,
    #[field(id = 5)]
    active: bool,
}

#[derive(Default, Serialize, Deserialize, Debug, PartialEq)]
struct Stock<'a> {
    #[serde(borrow)]
    sku: Vec<&'a str>,
    #[serde(borrow)]
    description: Vec<&'a str>,
    available: Vec<f64>,
    bin: Vec<u32>,
    tags: Vec<u8>,
    active: Vec<bool>,
}

impl<'a> Gather<Item<'a>, 5> for Stock<'a> {
    fn load(&mut self, rows: &[Item<'a>]) {
        let n = rows.len();
        reset(&mut self.sku, n);
        reset(&mut self.description, n);
        reset(&mut self.available, n);
        reset(&mut self.bin, n);
        reset(&mut self.tags, n);
        reset(&mut self.active, n);
        for row in rows {
            self.sku.push(row.sku);
            self.description.push(row.description);
            self.available.push(row.available);
            if let Some(bin) = row.bin {
                self.tags.push(2);
                self.bin.push(bin);
            } else {
                self.tags.push(1);
            }
            self.active.push(row.active);
        }
    }
    fn columns(&self) -> [ColumnInput<'_>; 5] {
        [
            ColumnInput::new(1, ColumnData::Text(&self.sku)),
            ColumnInput::new(2, ColumnData::Text(&self.description)),
            ColumnInput::new(3, ColumnData::F64(&self.available)),
            ColumnInput::new(4, ColumnData::U32(&self.bin)).with_tags(&self.tags),
            ColumnInput::new(5, ColumnData::Bool(&self.active)),
        ]
    }
}

fn writer<'a>(
    name: &'static str,
    expected: &[u8],
    mut write: impl FnMut(&mut Vec<u8>) + 'a,
) -> Timed<'a> {
    let mut out = vec![0xa5; expected.len()];
    write(&mut out);
    assert_eq!(out, expected, "{name}");
    case(name, expected.len(), move || {
        write(&mut out);
        black_box(out.as_slice());
    })
}

fn controls<T: Serialize + ?Sized>(data: &T) -> Vec<Timed<'_>> {
    let json = serde_json::to_vec(data).unwrap();
    let card = postcard::to_allocvec(data).unwrap();
    vec![
        writer("json", &json, move |out| {
            out.clear();
            serde_json::to_writer(out, black_box(data)).unwrap();
        }),
        writer("postcard", &card, move |out| {
            let n = postcard::to_slice(black_box(data), out).unwrap().len();
            out.truncate(n);
        }),
    ]
}

fn measure<'a, R: Record<'a> + Serialize, C: Gather<R, N>, const N: usize>(
    study: &Study,
    shape: &str,
    rows: &[R],
    ready: &C,
) {
    let n = rows.len();
    let frame = Columnar::encode(rows).unwrap();
    let general = General::encode(rows).unwrap();
    let template = Template::from_bytes(&General::encode::<R>(&[]).unwrap()).unwrap();
    let mut from_rows = controls(rows);
    let mut scratch = C::default();
    from_rows.push(writer("general", &general, |out| {
        General::encode_into(black_box(rows), out).unwrap()
    }));
    from_rows.push(writer("columnar", &frame, |out| {
        Columnar::encode_into(black_box(rows), out).unwrap()
    }));
    from_rows.push(writer("staged", &frame, |out| {
        let mut table = C::default();
        table.load(black_box(rows));
        Columnar::encode_columns_into::<R>(n, &table.columns(), out).unwrap();
    }));
    from_rows.push(writer("staged_reuse", &frame, move |out| {
        scratch.load(black_box(rows));
        Columnar::encode_columns_into::<R>(n, &scratch.columns(), out).unwrap();
    }));
    study.time(n, "columns", &format!("rows_{shape}"), from_rows);

    let mut from_buffers = controls(ready);
    from_buffers.push(writer("typed", &frame, |out| {
        Columnar::encode_columns_into::<R>(n, &black_box(ready).columns(), out).unwrap();
    }));
    from_buffers.push(writer("template", &frame, |out| {
        template
            .encode_columns_into(n, &black_box(ready).columns(), out, Limits::default())
            .unwrap();
    }));
    study.time(n, "columns", &format!("ready_{shape}"), from_buffers);
}

// Keep concrete lifetimes here so independent readers can borrow strings
// from the locally constructed reference frames.
pub(super) fn run(study: &Study, n: usize) {
    macro_rules! roundtrip {
        ($value:expr,$ty:ty) => {{
            let json = serde_json::to_vec(&$value).unwrap();
            let card = postcard::to_allocvec(&$value).unwrap();
            assert_eq!(serde_json::from_slice::<$ty>(&json).unwrap(), $value);
            let (decoded, tail) = postcard::take_from_bytes::<$ty>(&card).unwrap();
            assert!(tail.is_empty());
            assert_eq!(decoded, $value);
        }};
    }
    macro_rules! trial {
        ($shape:literal,$row:ty,$table:ty,$records:expr) => {{
            let rows: Vec<$row> = $records.collect();
            let mut table = <$table>::default();
            table.load(&rows);
            roundtrip!(rows, Vec<$row>);
            roundtrip!(table, $table);
            let encoded = Columnar::encode_columns::<$row>(n, &table.columns()).unwrap();
            assert_eq!(Columnar::decode::<$row>(&encoded).unwrap(), rows);
            assert_eq!(
                General::decode::<$row>(&General::encode(&rows).unwrap()).unwrap(),
                rows
            );
            measure(study, $shape, &rows, &table);
        }};
    }
    let codes: Vec<_> = (0..n).map(|i| format!("A-{i:06}")).collect();
    trial!("key", Key, Keys, codes.iter().map(|sku| Key { sku }));
    trial!(
        "stock",
        Item,
        Stock,
        codes.iter().enumerate().map(|(i, sku)| Item {
            sku,
            description: ["", "12 mm flange", "Ø 25.4 coupling", "二号 bracket"][i % 4],
            available: (i as f64 - 25.) * 0.125,
            bin: (i % 7 != 0).then_some((i % 65) as u32),
            active: i % 3 != 0,
        })
    );
    trial!(
        "ledger",
        Line,
        Ledger,
        (0..n).map(|i| Line {
            account: (i % 701 + 100) as u32,
            period: (i % 12 + 1) as u16,
            debit: i as u64 * 17,
            credit: i as u64 * 5 + 63,
            balance: i as i64 * 12 - 63,
            sequence: i as u32,
        })
    );
}

#[test]
fn direct_and_staged_writers_preserve_the_same_records() {
    for n in [1, 16, 200] {
        run(&Study::new(true, false), n);
    }
}
