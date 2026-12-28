//! Emit stable frame examples for independent language implementations.
use custom_serializer::{Delta, Layout, Presence, Record, Snapshot};

#[derive(Record, Debug, Clone, PartialEq)]
#[record(id = 413, version = 2)]
struct Entry<'a> {
    #[field(id = 1, max_len = 16, tag = 12)]
    code: &'a str,
    #[field(id = 2)]
    count: i64,
    #[field(id = 3)]
    price: u64,
    #[field(id = 4)]
    ratio: f64,
    #[field(id = 6, max_len = 19)]
    note: Presence<&'a str>,
    #[field(id = 7)]
    checked: Option<bool>,
    #[field(id = 8, max_len = 5)]
    bytes: &'a [u8],
    #[field(id = 9)]
    temp: f32,
    #[field(id = 10)]
    a: u8,
    #[field(id = 11)]
    b: u16,
    #[field(id = 12)]
    c: u32,
    #[field(id = 13)]
    d: i8,
    #[field(id = 14)]
    e: i16,
    #[field(id = 15)]
    f: i32,
}

fn emit(name: &str, buf: &[u8]) {
    print!("{name} ");
    for byte in buf {
        print!("{byte:02x}")
    }
    println!()
}

// The test driver prefixes each case with its length. Keep allocation bounded
// and use the same checked public decoder and encoder as a caller.
fn check_corpus() -> custom_serializer::Result<()> {
    use std::io::{self, Read};
    let mut input = io::stdin().lock();
    let mut verdicts = String::new();
    let mut size = [0; 4];
    loop {
        if input.read(&mut size[..1]).expect("read sample count") == 0 {
            break;
        }
        input
            .read_exact(&mut size[1..])
            .expect("read sample prefix");
        let len = u32::from_le_bytes(size) as usize;
        assert!(
            len <= 8192 && verdicts.len() < 100_000,
            "invalid test corpus size"
        );
        let mut data = vec![0; len];
        input.read_exact(&mut data).expect("read sample");
        let one = custom_serializer::decode_one::<Entry>(&data);
        let scan = custom_serializer::rows::<Entry>(&data);
        let index = match data.get(4) {
            Some(1) => Some(custom_serializer::General::index::<Entry>(&data)),
            Some(4) => Some(custom_serializer::Compact::index::<Entry>(&data)),
            _ => None,
        };
        match custom_serializer::decode::<Entry>(&data) {
            Ok(rows) => {
                assert_eq!(Layout::peek(&data)?.encode(&rows)?, data);
                if let Some(index) = index {
                    let index = index?;
                    assert_eq!(index.len(), rows.len());
                    assert_eq!(index.copy_range(0..index.len())?, data);
                    for (i, row) in rows.iter().enumerate() {
                        assert!(index.get(i)?.expect("missing indexed row").wire_eq(row)?);
                    }
                }
                let mut scan = scan?;
                for record in &rows {
                    assert!(scan.next().expect("missing record")?.wire_eq(record)?);
                }
                assert!(scan.next().is_none());
                scan.finish()?;
                if let [record] = rows.as_slice() {
                    assert!(one?.wire_eq(record)?);
                } else {
                    assert!(one.is_err());
                }
                verdicts.push('1');
            }
            Err(_) => {
                assert!(scan.and_then(|reader| reader.finish()).is_err());
                if let Some(index) = index {
                    assert!(index.is_err());
                }
                assert!(one.is_err());
                verdicts.push('0');
            }
        }
    }
    println!("{verdicts}");
    Ok(())
}

fn check_updates(rows: &[Entry<'_>]) -> custom_serializer::Result<()> {
    use std::io::{self, Read, Write};
    let mut input = io::stdin().lock();
    let mut output = io::BufWriter::new(io::stdout().lock());
    let mut size = [0; 4];
    while input.read(&mut size[..1]).expect("sample count") != 0 {
        input.read_exact(&mut size[1..]).expect("sample prefix");
        let n = u32::from_le_bytes(size) as usize;
        assert!(n <= 8192, "oversized test message");
        let mut packet = vec![0; n];
        input.read_exact(&mut packet).expect("sample");
        let mut page = Snapshot::new(915, 17, rows.to_vec());
        let result = match page.refresh(&packet) {
            Ok(_) => page.encode(Layout::General)?,
            Err(_) => {
                assert_eq!(page.revision(), 17);
                assert_eq!(page.rows(), rows);
                Vec::new()
            }
        };
        output
            .write_all(&(result.len() as u32).to_le_bytes())
            .expect("length");
        output.write_all(&result).expect("snapshot");
    }
    output.flush().expect("flush results");
    Ok(())
}

fn main() -> custom_serializer::Result<()> {
    #[cfg(feature = "bindings")]
    match std::env::args().nth(1).as_deref() {
        Some("--python") => {
            print!(
                "{}",
                custom_serializer::Bindings::for_record::<Entry>()?.python
            );
            return Ok(());
        }
        Some("--typescript-line") => {
            // Exercise the generated row literal with unsorted declarations
            // and a nullable field that still has to appear in each row.
            #[derive(Record)]
            #[record(id = 414, version = 1)]
            struct Line<'a> {
                #[field(id = 3)]
                posted: bool,
                #[field(id = 1, client_name = "part.no", max_len = 48)]
                code: &'a str,
                #[field(id = 2)]
                cost: Option<f64>,
                #[field(id = 4)]
                serial: u64,
            }

            print!(
                "{}",
                custom_serializer::Bindings::for_record::<Line>()?.typescript
            );
            return Ok(());
        }
        Some("--typescript") => {
            print!(
                "{}",
                custom_serializer::Bindings::for_record::<Entry>()?.typescript
            );
            return Ok(());
        }
        _ => {}
    }
    if std::env::args().any(|a| a == "--corpus") {
        return check_corpus();
    }
    let mut rows = vec![
        Entry {
            code: "0001-Ø",
            count: i64::MIN,
            price: u64::MAX,
            ratio: -0.0,
            note: Presence::Missing,
            checked: Some(false),
            bytes: &[0, 255, 3],
            temp: -1.25,
            a: 255,
            b: 65535,
            c: u32::MAX,
            d: -128,
            e: i16::MIN,
            f: i32::MIN,
        },
        Entry {
            code: "\u{feff}中\0💡",
            count: i64::MAX,
            price: 0,
            ratio: 0.125,
            note: Presence::Null,
            checked: None,
            bytes: &[],
            temp: 0.0,
            a: 0,
            b: 256,
            c: 127,
            d: 127,
            e: 324,
            f: -8910,
        },
        Entry {
            code: "",
            count: -1,
            price: 128,
            ratio: 123.5,
            note: Presence::Value("01.2300"),
            checked: Some(true),
            bytes: &[1, 2, 3, 4, 5],
            temp: 3.25,
            a: 1,
            b: 42,
            c: 128,
            d: 0,
            e: 0,
            f: 0,
        },
    ];
    if std::env::args().any(|a| a == "--updates") {
        return check_updates(&rows);
    }
    for layout in [
        Layout::General,
        Layout::Fixed,
        Layout::Columnar,
        Layout::Compact,
    ] {
        for row in &rows {
            let frame = layout.encode(std::slice::from_ref(row))?;
            assert!(custom_serializer::decode_one::<Entry>(&frame)?.wire_eq(row)?);
        }
        let b = layout.encode(&rows)?;
        let back = custom_serializer::decode::<Entry>(&b)?;
        assert_eq!(rows, back);
        assert!(back[0].ratio.is_sign_negative());
        emit(&format!("{layout:?}"), &b);
    }
    emit(
        "Template",
        &custom_serializer::General::encode::<Entry>(&[])?,
    );
    let snap = Snapshot::new(915, 17, rows.clone());
    rows[1].note = Presence::Value("Revised");
    emit("Delta", &Delta::encode(&snap, 19, &rows)?);
    Ok(())
}
