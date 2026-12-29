# Custom Serializer

Define a typed Rust record once, then choose how to store a batch. The same record can produce length-prefixed rows, fixed slots, compact integers or a table of columns. Each frame identifies its schema, version and layout. The default Rust library uses only the standard library at runtime. An optional integration adds Serde traits.

**Private development preview.** Use a path dependency or the source archive. The format is experimental. Registry publishing is disabled. All examples use synthetic data. The [adoption guide](docs/adoption.md) walks through a read-only page in an existing application.

## Try it

```sh
cargo run --locked --example parts
cargo test --locked
```

To try the full [read-only inventory pilot](docs/pilot.md), use Python 3.11 or later and Node 24. The first command below needs no npm install. The browser export also uses the pinned TypeScript compiler.

```sh
python tools/pilot.py --debug
npm ci --ignore-scripts --prefix bindings/typescript
python tools/pilot.py --debug --demo target/inventory.html
```

Open `target/inventory.html` to compare four layouts, apply a delivery, skip a revision, and recover a full page. The demo runs offline with fictional parts. The [complete distribution](docs/development.md#complete-distribution) includes this file ready to open.

```rust
use custom_serializer::{General, Record};

#[derive(Debug, PartialEq, Record)]
#[record(id = 17, version = 1)]
struct Part<'a> {
    #[field(id = 1, max_len = 24)]
    code: &'a str,
    #[field(id = 2)]
    quantity: i32,
}

fn main() -> custom_serializer::Result<()> {
    let parts = [Part { code: "0003-Ø", quantity: 12 }];
    let bytes = General::encode(&parts)?;
    let decoded = General::decode::<Part>(&bytes)?;
    assert_eq!(parts.as_slice(), decoded);
    Ok(())
}
```

The derive macro uses field IDs in ascending order. Reordering Rust fields or changing their names preserves their identities. Text lengths are byte counts. Use `&str` and `&[u8]` to borrow from a frame, `String` and `Vec<u8>` to own a copy, or `BoundedText<N>` for small inline strings. An oversized value fails without truncation.

## Choose a layout

| Layout | Best starting point | Trade-off |
| --- | --- | --- |
| General | Mixed rows and variable strings | Four bytes per variable length |
| Fixed | Records with known upper bounds | Reserves the full width even for nulls |
| Compact | Small integer values or payload budgets | More work for large integers |
| Columnar | Scans and repeated reads of selected fields | A directory and one pass per column |

Choose directly with `General::encode`, set a default with `#[record(id = 17, version = 1, layout = "compact")]`, or call `Layout::select::<Part>(Goal::Scan, &peer_layouts)`. Selection uses the declared schema and allowed layouts once per batch. It never probes incoming data to guess the format. A goal is a preference. Use an explicit layout for a hard requirement. The [workflow example](examples/workflow.rs) covers negotiation, column access, reusable storage and deltas.

Already have typed columns? [Bind slices to field IDs](docs/api.md#write-from-existing-columns) to emit an ordinary Columnar frame. The Python client can [use packed inputs](bindings/README.md#write-packed-python-columns).

When records come from another model, `General::encode_iter(source.iter().map(convert))` writes records one by one without collecting a page. If conversion can fail, use [`try_encode_iter`](docs/api.md#fallible-projection) to preserve the error. Fixed and Compact provide the same interface. The iterator must have an exact length.

For a response that must contain exactly one record, `General::decode_one::<Part>(&bytes)?` returns it directly and rejects empty or larger batches. All layouts support this operation. Use `custom_serializer::decode_one` to dispatch by layout. Borrowed records need no result vector or per-string copies.

For a lookup inside a larger batch, `Fixed::index::<Part>(&bytes)?.get(i)?` checks frame structure and reads just that slot. Invalid contents in other rows are detected only when those rows are read. Use `Fixed::decode` to validate everything eagerly.

For repeated reads of variable-width rows, `General::index` and `Compact::index` check the entire frame once. They keep four bytes of offsets per record and let a relay copy a page into another frame without serializing values again. For a single pass, try `rows::<Part>(&bytes)?.finish()?` to check all records with bounded storage. See the [Rust API guide](docs/api.md#look-up-a-record-or-forward-a-range).

If an immutable store can verify a byte range, [keep a row directory](docs/api.md#read-a-page-from-external-storage) after releasing the original General or Compact frame. Read a page with one request for its exact payload. The host verifies access and content on each request.

All layouts support `encode_into`. It replaces a vector's contents while retaining usable capacity. A failed write clears the destination. For page refreshes, `custom_serializer::decode_into(&bytes, &mut rows)` or `General::decode_into(&bytes, &mut rows)` can reuse existing `String` and `Vec<u8>` storage. Errors clear the entire destination. To preserve a previous page, decode separately and swap on success. Call `custom_serializer::decode::<Part>(&frame)` to dispatch from a checked layout ID. Use a layout-specific reader to reject other formats.

Enable `bindings` and call `Bindings::for_record::<Part>()?` to generate a Python TypedDict, TypeScript declarations, and checked named clients from a Rust record. Applications using numeric field IDs can still export `General::encode::<Part>(&[])?` as a trusted template. See the [client guide](bindings/README.md).

For a stream with application-level key or total checks, [approve a proposed snapshot](bindings/README.md#check-a-candidate-before-retaining-it) in Python or TypeScript. Rust exposes [the checked replacement iterator](docs/api.md#check-keys-and-totals-before-publication). Rejected proposals leave the previous revision in place.

## Model the values

- `Option<T>` distinguishes a nullable field from a present value. `Presence<T>` adds an explicit missing state. False, zero and empty text remain values.
- The built-in types cover signed and unsigned integers through 64 bits, finite floats, booleans, UTF-8 and bytes. Wire order is little-endian.
- Implement `Wire` for your own types or use `#[field(id = 5, with = AdapterType)]` for a field-specific conversion. Preserve exact amounts as scaled integers or text with a semantic tag. See [a checked conversion](tests/adapters.rs).
- Normal decoding requires matching versions and descriptors. `decode_compatible` accepts an older descriptor prefix only when all new fields permit omission. See the [compatibility rules](docs/format.md).
- Keep a `Snapshot` for an ordered selection. `Delta::encode` compares field representations using `Record::wire_eq` and `Delta::encode_known` accepts trusted change positions. `Delta::encode_if_sparse` stops when a caller-set change budget is exceeded so the application can send a complete page. A receiver validates the entire patch before changing the snapshot.
- For frequent updates to owned records, `page.apply_reusing(&patch, &mut spare)` lets the next patch reuse the strings and byte buffers of displaced rows. Keep the spare vector private to the same stream. See the [adoption guide](docs/adoption.md#reuse-replacement-storage).

## Build and quality

Use Rust 1.85 or newer. General is always available. Default features are `derive`, `fixed`, `compact`, `columnar` and `delta`. An opt-in `serde` feature adds support for `BoundedText` and `Presence` on existing JSON routes. See [using one Rust record with JSON and binary data](docs/development.md#json-interoperability). For a minimal build run `cargo build --locked -p custom-serializer --no-default-features`.

| Task | Command |
| --- | --- |
| Fast local verification | `python tools/check.py --quick` |
| Full Rust and cross-language verification | `python tools/check.py` |
| Include generated frames and extensive mutations | `python tools/check.py --stress` |
| Reproduce timings and retain samples | `python tools/bench.py` |
| Compare direct and vector reads of one record | `python tools/bench.py --single` |
| Compare 59 patterns of changed rows | `python tools/bench.py --sweep` |
| Compare indexes, scans, lookups and range copies | `python tools/bench.py --index` |
| Compare fresh writes, prepared pages and replacement | `python tools/bench.py --pages` |
| [Compare contiguous and vectored writes over loopback](docs/performance.md#sending-a-prepared-page-over-tcp) | `python tools/bench.py --transport` |
| Compare change packets with matching prepared controls | `python tools/bench.py --revisions` |
| [Check and commit the same Rust changes in three formats](docs/performance.md#checking-a-rust-refresh) | `python tools/bench.py --approval` |
| Compare exclusive and immutable batch updates | `python tools/bench.py --exclusive` |
| [Compare writes from rows and existing columns](docs/performance.md#writing-from-rows-and-columns) | `python tools/bench.py --columns` |
| Compare complete frame validation paths | `python tools/bench.py --validation` |
| [Inspect matched Rust timings offline](docs/performance.md#inspect-two-studies-together) | `python tools/report.py --pair docs/measurements/pages-primary docs/measurements/pages-repeat --output target/pages.html` |
| [Compare full and incremental approval](docs/pilot.md#measure-checked-refreshes) | `python tools/pilot.py --debug --runs 1 --samples 1 --refresh-output target/refresh-smoke` |
| Check a saved application study | `python tools/pilot.py --verify docs/measurements/pilot-primary` |
| Check the published comparison | `python tools/bench.py --compare docs/measurements/primary docs/measurements/repeat` |
| Create the Rust archives and source ZIP | `python tools/package.py` |
| Build a complete private distribution | `python tools/build.py --native --output target/distribution` |

The [development guide](docs/development.md) lists prerequisites, feature combinations, release gates and the private consumer setup. The [performance guide](docs/performance.md) covers Rust measurements. The [inventory pilot](docs/pilot.md) compares checked writers end to end. The [batching study](docs/batching.md) isolates the effect of making fewer requests. See [portable codecs](bindings/README.md), [verification](docs/verification.md), [security](SECURITY.md), [contributing](CONTRIBUTING.md) and the [glossary](GLOSSARY.md).
