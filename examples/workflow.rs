//! A page refresh with explicit layout negotiation and positional changes.
//! The data is synthetic. The stream ID would come from the application.
use custom_serializer::{Columnar, Delta, Goal, Layout, Limits, Record, Snapshot, Value};

#[derive(Debug, PartialEq, Record)]
#[record(id = 17, version = 1)]
struct Part<'a> {
    #[field(id = 1, max_len = 24)]
    code: &'a str,
    #[field(id = 2)]
    quantity: i32,
}

fn main() -> custom_serializer::Result<()> {
    let peers = [Layout::General, Layout::Columnar];
    let layout = Layout::select::<Part>(Goal::Scan, &peers)?;
    assert_eq!(layout, Layout::Columnar);
    let parts = [
        Part {
            code: "A-0001",
            quantity: 12,
        },
        Part {
            code: "B-0002",
            quantity: 3,
        },
    ];
    let mut buffer = Vec::new();
    layout.encode_into(&parts, &mut buffer, Limits::default())?;

    // Get a total without allocating records. The entire frame is checked.
    let columns = Columnar::view::<Part>(&buffer)?;
    let quantities = columns.column(2).expect("field 2 belongs to this schema");
    let total: i64 = quantities
        .values()
        .map(|value| match value {
            Value::I32(n) => i64::from(n),
            _ => unreachable!("field 2 has a checked type"),
        })
        .sum();
    assert_eq!(total, 15);

    let mut page = Snapshot::new(884, 1, custom_serializer::decode::<Part>(&buffer)?);
    let updated = [
        Part {
            code: "A-0001",
            quantity: 12,
        },
        Part {
            code: "B-0002",
            quantity: 5,
        },
    ];
    let patch = Delta::encode_known(&page, 2, &updated, &[1])?;
    assert_eq!(
        Delta::encode_if_sparse(&page, 2, &updated, 1)?.as_deref(),
        Some(patch.as_slice())
    );
    // A zero-change budget requests a full response as soon as a row differs.
    assert!(Delta::encode_if_sparse(&page, 2, &updated, 0)?.is_none());
    // Displaced records can supply storage for the next update on this stream.
    let mut spare = Vec::new();
    assert_eq!(page.apply_reusing(&patch, &mut spare)?, 1);
    assert_eq!(page.rows(), updated);
    assert_eq!(spare.as_slice(), &parts[1..]);
    assert!(page.apply(&patch).is_err()); // stale base

    // Borrowed rows must finish using their source bytes before a refill.
    drop((spare, page));
    layout.encode_into(&updated, &mut buffer, Limits::default())?;
    assert_eq!(Columnar::decode::<Part>(&buffer)?, updated);
    println!(
        "Validated {} rows, original total {total}, applied one change",
        updated.len()
    );
    Ok(())
}
