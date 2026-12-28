Use the `Record` derive on a struct with stable field IDs. Select a layout for the batch.
The library checks the schema, field boundaries, value domains and configured limits.
All four layouts allow borrowed or owned fields.

```rust
use custom_serializer::{General, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 71, version = 1)]
struct Item<'a> {
    #[field(id = 1, max_len = 16)]
    code: &'a str,
    #[field(id = 2)]
    on_hand: i32,
}

let items = [Item { code: "A-003", on_hand: 18 }];
let mut output = Vec::new();
General::encode_into(&items, &mut output)?;
let decoded = General::decode::<Item>(&output)?;
assert_eq!(items.as_slice(), decoded);
let only = General::decode_one::<Item>(&output)?;
assert_eq!(only, items[0]);
# Ok::<(), custom_serializer::Error>(())
```

[`General`] is always available. [`Layout::select`] chooses among compiled implementations and
the layouts understood by a peer. [`decode`] dispatches once per frame. For untrusted
input, specify [`Limits`] and validate authority and application rules separately.

Use [`decode_one`] when the caller requires exactly one record. It accepts a normal
one-row frame and rejects both empty and larger batches. It checks the complete
frame, including all column offsets, without allocating a result vector.
Borrowed strings and bytes point into the frame. Owned fields and custom adapters
may still allocate. Use [`decode_one_with_limits`] to enforce application bounds.
Each layout also exposes both functions for callers that require a specific layout.

## Fallible projection

Use `try_encode_iter` when converting a field can fail. The following conversion rejects a quantity that cannot fit the chosen wire type. An application can use its own error type if it implements `From<custom_serializer::Error>`.

```rust
use custom_serializer::{Error, General, Record, Result};

#[derive(Record)]
#[record(id = 29, version = 1)]
struct Balance {
    #[field(id = 1)]
    quantity: i32,
}

fn project(quantity: i64) -> Result<Balance> {
    let quantity = i32::try_from(quantity).map_err(|_| Error::Invalid("quantity range"))?;
    Ok(Balance { quantity })
}

let values = [8_i64, -2, i64::MAX];
let mut frame = Vec::new();
let result = General::try_encode_iter_into(values.into_iter().map(project), &mut frame);
assert_eq!(result, Err(Error::Invalid("quantity range")));
assert!(frame.is_empty());
```

General, Compact and Fixed support both iterator forms. They require an exact length. Conversion stops at the first failure. For a reusable buffer with explicit limits use `try_encode_iter_into_with_limits`.

## Write from existing columns

With the `columnar` feature, pass one borrowed column per field, in increasing field ID order. This produces an ordinary Columnar frame. The reader needs no new format or schema. Use `encode_columns_into` to reuse an allocation and `encode_columns_into_with_limits` to set explicit bounds. On error the destination becomes empty.

```rust
# #[cfg(feature = "columnar")]
# {
use custom_serializer::{Columnar, ColumnData, ColumnInput, Limits, Presence, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 221, version = 1)]
struct Count {
    #[field(id = 1)]
    bin: u16,
    #[field(id = 4, tag = 100)]
    units: Presence<i32>,
}

let columns = [
    ColumnInput::new(1, ColumnData::U16(&[1, 5, 9])),
    ColumnInput::new(4, ColumnData::I32(&[-2])).with_tags(&[0, 2, 1]),
];
let mut buf = Vec::new();
Columnar::encode_columns_into_with_limits::<Count>(
    3, &columns, &mut buf, Limits::portable(),
)?;
let expected = [
    Count { bin: 1, units: Presence::Missing },
    Count { bin: 5, units: Presence::Value(-2) },
    Count { bin: 9, units: Presence::Null },
];
assert_eq!(buf, Columnar::encode(&expected)?);
assert_eq!(Columnar::decode::<Count>(&buf)?, expected);
# }
# Ok::<(), custom_serializer::Error>(())
```

Only present values occupy slots in the input. If tags are supplied, every row has one byte. Missing (0) requires an optional field. Null (1) requires a nullable or optional field. Present (2) consumes the next value, which may be empty. Omit the tags for an entirely present column. The schema supplies application tags such as 100 above. Convert quantities into their declared units first. This path checks wire values and skips application adapters.

Use `ColumnData::LittleEndian` for a packed slice. Fixed-width scalars have no offsets or padding. Booleans use one byte containing 0 or 1 and floats must be finite. Text and bytes require a separate array of little-endian u32 byte offsets with one leading zero and one exclusive end per present value. Offsets must be nondecreasing and end exactly at the data length. Text boundaries must each be valid UTF-8. The writer converts these offsets to the usual per-value lengths.

With `bindings`, `template.encode_columns_into(count, &columns, &mut buf, limits)` uses the same checks with a trusted runtime schema. The borrowed inputs are needed only for the call. Keep all columns in the same row order, authorized scope and source revision. The frame contains no proof that two same-length inputs describe the same records. Measure any sorting, column construction and conversion along with the write when starting from rows.

The [Python](../bindings/README.md#write-packed-python-columns) and [TypeScript](../bindings/README.md#write-packed-typescript-columns) clients accept the same packed wire types and produce the same frame.

## Declarations

A record must use nonzero identifiers, named fields and no more than one borrow lifetime.
The field identifier identifies data across renames. Two fields cannot share an ID.

```compile_fail
use custom_serializer::Record;
#[derive(Record)]
#[record(id = 1, version = 1)]
struct Collision {
    #[field(id = 1)]
    code: String,
    #[field(id = 1)]
    count: i64,
}
```

Missing IDs and invalid layout names are rejected when deriving the record.

```compile_fail
use custom_serializer::Record;
#[derive(Record)]
#[record(id = 1, version = 1)]
struct Missing { code: String }
```

```compile_fail
use custom_serializer::Record;
#[derive(Record)]
#[record(id = 1, version = 1, layout = "unknown")]
struct Invalid {
    #[field(id = 2)]
    count: u32,
}
```

A borrowed record cannot outlive the bytes it refers to.

```compile_fail
use custom_serializer::{General, Record};
#[derive(Record)]
#[record(id = 77, version = 1)]
struct Name<'a> {
    #[field(id = 1)]
    value: &'a str,
}
fn dangling() -> Vec<Name<'static>> {
    let bytes = General::encode(&[Name { value: "short-lived" }]).unwrap();
    General::decode(&bytes).unwrap()
}
```

An explicit field bound may narrow a type's capacity. Widening it would let a peer
produce a value the Rust reader cannot accept.

```compile_fail
use custom_serializer::{BoundedText, Record, Schema};
#[derive(Record)]
#[record(id = 90, version = 1)]
struct TooWide {
    #[field(id = 1, max_len = 8)]
    code: BoundedText<4>,
}
const TEMPLATE: Schema = TooWide::SCHEMA;
fn main() { println!("{TEMPLATE:?}"); }
```

## Look up a record or forward a range

`General::index` and `Compact::index` validate every record, then keep one 32-bit end offset per row and a reference to the input bytes. A malformed last record prevents access to the first. The explicit `index_with_limits` variant charges the offset table plus one temporary record to `max_row_storage`. As with decoding, the input buffer and separately allocated child values are outside that storage budget. A lookup reruns the typed reader for one row, including custom conversions.

```rust
use custom_serializer::{General, Record};
#[derive(Record, Debug, PartialEq)]
#[record(id = 17, version = 1)]
struct Part<'a> {
    #[field(id = 1)]
    code: &'a str,
}
let batch = [Part { code: "A" }, Part { code: "B-2" }];
let bytes = General::encode(&batch)?;
let parts = General::index::<Part>(&bytes)?;
assert_eq!(parts.get(1)?.unwrap().code, "B-2");
assert!(parts.get(2)?.is_none());
let mut page = Vec::new();
parts.copy_range_into(1..2, &mut page)?;
assert_eq!(page, General::encode(&batch[1..])?);
# Ok::<(), custom_serializer::Error>(())
```

Both `copy_range` and `copy_range_into` produce a complete frame with the same schema and layout. The half-open interval may be empty. A reversed or out-of-bounds range fails and clears the destination. The caller must still authorize every record in the result. A different selection needs a different stream. For one pass use `rows`. When enough memory is available, a vector of already decoded records usually wins on subsequent access.

## Prepare once and serve a page

```rust
use custom_serializer::{General, Limits, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 611, version = 1)]
struct Line {
    #[field(id = 1)]
    key: u32,
}

let lines = [Line { key: 7 }, Line { key: 18 }, Line { key: 6 }];
let batch = General::prepare_with_limits(&lines, Limits::portable())?;
let mut page = Vec::new();
batch.copy_selected_into(&[2, 0], &mut page)?;
assert_eq!(General::decode::<Line>(&page)?, [Line { key: 6 }, Line { key: 7 }]);
let changed = General::prepare_with_limits(&[Line { key: 20 }], Limits::portable())?;
let updated = batch.replaced(&[1], &changed)?;
# #[cfg(feature = "delta")]
{
    let mut original = custom_serializer::Snapshot::new(42, 3, Vec::from(lines));
    let message = changed.select_range(0..1)?.delta(original.checkpoint(), 4, &[1])?;
    let mut delta = Vec::new();
    message.write_into(&mut delta)?;
    original.apply(&delta)?;
    assert_eq!(original.rows()[1].key, 20);
}
let selected = updated.select(&[1, 0])?;
let mut packet = vec![0; selected.byte_len()];
selected.write_exact(&mut packet)?;
let range = updated.select_range(1..3)?;
let mut transport = Vec::new();
range.write_to(&mut transport).expect("in-memory sink");
assert_eq!(transport, General::encode(&[Line { key: 20 }, Line { key: 6 }])?);
let slices: Vec<_> = range.segments()
    .map(|part| std::io::IoSlice::new(part.bytes))
    .collect();
assert_eq!(slices.iter().map(|slice| slice.len()).sum::<usize>(), range.byte_len());
assert_eq!(General::decode::<Line>(&packet)?, [Line { key: 20 }, Line { key: 7 }]);
# Ok::<(), custom_serializer::Error>(())
```

`General::prepare` and `Compact::prepare` encode every input once. The returned [`PreparedBatch`] owns the entire frame plus four bytes per row for offsets. Use `batch.allocated_bytes()` to include spare capacity in both buffers. Budget separately for the batch value, allocator overhead and any external selections. The frame must fit the byte and dimension limits. Offsets count against the row storage limit. Preparation costs at least one full encode and makes sense when multiple requests reuse the same source. Use `Template::try_prepare` with the `bindings` feature for dynamic General inputs. Enable `compact` too for `Template::try_prepare_compact`.

For an incoming frame and a trusted dynamic template, `template.prepare_frame(bytes, limits)` (General) or `template.compact().prepare_frame(bytes, limits)` (Compact) checks the descriptors, dimensions, payload length and every cell before returning a [`PreparedBatch`]. It copies the frame once and retains four bytes per row. This avoids building application records for a relay. To transfer ownership of an existing vector, use `prepare_owned_frame` and charge any spare capacity. For borrowed typed inputs use `General::index` or `Compact::index`. Check the surrounding stream and authorization separately. These methods require a bare frame in the specified layout.

To capture a projection in one pass, feed `General::prepare_iter` or `Compact::prepare_iter` an exact-size iterator. This keeps one projected record live at a time. `try_prepare_iter` propagates the first projection error and discards the unfinished batch. Both variants have a `_with_limits` form and reject an iterator that ends early or yields extra records. The offset budget covers the index. Budget the source and any application-owned allocations in the iterator separately.

```rust
use custom_serializer::{General, Limits, Record};
#[derive(Record)]
#[record(id = 40, version = 1)]
struct Entry<'a> {
    #[field(id = 1, max_len = 16)]
    code: &'a str,
    #[field(id = 2)]
    count: u32,
}
let source = [("A2", 10), ("A9", 5)];
let rows = source.iter().map(|&(code, count)| Entry { code, count });
let batch = General::prepare_iter_with_limits(rows, Limits::portable())?;
let selected = batch.select_range(1..2)?;
let mut frame = vec![0; selected.byte_len()];
selected.write_exact(&mut frame)?;
assert_eq!(General::decode::<Entry>(&frame)?[0].code, "A9");
# Ok::<(), custom_serializer::Error>(())
```

Use `batch.records::<Item<'_>>()?` with a matching record type to read General or Compact data directly. The iterator borrows the batch and uses the offsets to skip rows in either direction. Its items are fallible, so handle each conversion error. A nonempty batch needs room for one temporary record alongside its row ends. This check also applies to frames prepared through a template.

Both [`PreparedBatch`] and [`RowIndex`] can copy a range or selected positions. A selection uses zero-based positions in caller order. Repeats count toward every output limit. The reader sees ordinary version 1 bytes, with no offsets on the wire. With the `delta` feature, `copy_snapshot_into(stream, revision, positions, &mut page)` includes the 20-byte envelope in the byte limit. Rejected requests clear the destination and leave the batch usable. Check authorization on each request and change streams whenever order, membership or authority changes.

When a destination needs an exact allocation, use `select(positions)` to check the order and calculate the result size. This borrows the source and positions without allocating. With the `delta` feature, call `selected.snapshot(stream, revision)?` before asking for `byte_len()` to include the envelope. `write_exact` fills a slice of exactly that length. A size error leaves that slice untouched.

With the same feature, `selected.delta(checkpoint, revision, targets)?` sends just the changes from checked General rows. Select source rows in the order of their **destination** positions. The targets must increase strictly and fit the checkpoint. For example, source positions `[2, 0, 2]` can replace destinations `[1, 3, 7]`. Confirm that the mapping preserves record identities and covers every change. The wire count, envelope, positions and row bytes are checked before writing. Use `write_into` to reuse a vector, or `byte_len` and `write_exact` for a preallocated destination. This path also works from a checked General row index. Compact data and selections already wrapped as snapshots are rejected. When membership, order or authority changes, start a new stream.

For consecutive rows, `select_range(start..end)` checks two endpoints in constant time. Empty ranges through the end of the source are valid. Reversed or out-of-bounds ranges fail. Writing the bytes still costs time proportional to their length.

For blocking I/O, `selection.write_to(&mut writer)` sends borrowed slices in groups of up to 16. This also handles snapshot envelopes. It requires no heap allocation in the library and never flushes the destination. It retries interruptions, advances through short writes and reports zero progress. The sink controls buffering. A writer with only scalar writes may make one system call per fragment. Compare a buffered writer or `write_into` with a reusable buffer on scattered pages.

An I/O error can leave a partial message at the destination. Stop using that stream or repair the destination before retrying. A new call starts at byte zero. For nonblocking output, retain the selection and track progress through `segments()` yourself. See [`Write::write_vectored`](https://doc.rust-lang.org/std/io/trait.Write.html#method.write_vectored) for the sink contract.

For a destination that can consume borrowed buffers, `segments()` iterates over header fragments followed by runs of whole rows. The iterator needs no temporary output buffer. Write each fragment literally when `frame_offset` is `None`. When present, the offset identifies the exact borrowed bytes in the original frame. Pin that source and reauthorize the requested positions before reusing any offset. Repeated positions must still appear in the output. A vectored writer can make partial progress, so keep the selection alive and handle short writes. Bound the segment count or fall back to a contiguous buffer for scattered pages.

For a small change to a stable sequence, prepare just the replacement records and call `batch.replaced(&positions, &patch)`. Positions must increase strictly, with one per patch record. The layout, field descriptors, schema ID, version and limits must match. The operation copies the resulting body and offsets once, preserving both inputs. Budget memory for the old, patch and new batch at the same time. Rebuilding is usually simpler when most records change. The caller verifies keys and invalidates affected selections, aggregates and caches before publishing a new revision.

With exclusive access, use `batch.replace_in_place(&positions, &patch)`. All checks finish before any write. When each changed record keeps its own encoded length, the batch overwrites only the changed records. For length changes it moves intervening rows and adjusts their offsets. It requests extra storage only if the final frame exceeds the current capacity. A rejected update leaves the existing batch usable. Keep `replaced` for immutable revisions in use by other readers.

```rust
use custom_serializer::{General, Record};
#[derive(Record, Debug, PartialEq)]
#[record(id = 39, version = 1)]
struct Stock {
    #[field(id = 1)]
    key: u32,
    #[field(id = 2)]
    count: i32,
}
let mut shelf = General::prepare(&[Stock { key: 9, count: 2 }])?;
let patch = General::prepare(&[Stock { key: 9, count: 5 }])?;
shelf.replace_in_place(&[0], &patch)?;
assert_eq!(General::decode::<Stock>(shelf.as_bytes())?[0].count, 5);
# Ok::<(), custom_serializer::Error>(())
```

### Relay from a checked input buffer

With the `bindings` feature, compile a trusted empty General frame as a `Template`. Use `validate_frame` to check a complete message and get the row count with no row or offset allocation. If a selection will follow, call `index_frame_into` once to validate all records and reuse the offsets across reads. Both verify the General wire rules. A typed read still owns adapter conversions and the host must check access and business rules. The input stays borrowed until the view, selections and segments are finished. Pass the exact slice the upstream reader filled. Spare bytes in a receive buffer would make a different, invalid frame.

```rust
# #[cfg(feature = "bindings")]
# {
use custom_serializer::{General, Limits, Record, Template};

#[derive(Record)]
#[record(id = 184, version = 1)]
struct Product {
    #[field(id = 1)]
    id: u64,
}

let template = Template::from_bytes(&General::encode::<Product>(&[])?)?;
let frame = General::encode(&[Product { id: 17 }, Product { id: 20 }])?;
let limits = Limits::portable();
let mut offsets = Vec::new();
let mut response = Vec::new();
let checked = template.index_frame_into(&frame, &mut offsets, &limits)?;
checked.select_range(1..2)?.write_into(&mut response)?;
assert_eq!(response, General::encode(&[Product { id: 20 }])?);
# }
# Ok::<(), custom_serializer::Error>(())
```

`RowIndex::view` and `PreparedBatch::view` supply the same `FrameRows` interface. A view borrows the complete source. Forward only the authorized selection. If the frame must outlive a temporary buffer, use `prepare_frame` to retain a checked copy. When the caller already owns a vector it can give up, `prepare_owned_frame` keeps that allocation. Charge its entire capacity against the retention budget. Decoding limits apply to the length of the supplied frame.

For a runtime schema containing only required booleans, only required F32s or only required F64s, `try_decode` checks one bounded slice per row. Both General and Compact still reject invalid booleans and nonfinite values. The visitor sees the same row order and can return an error before later rows are read. A trailing-byte error can still follow successful visits.

With both `compact` and `bindings`, use `template.compact()` to borrow the same trusted schema for Compact. The original template stays General. The Compact reader checks canonical integers, lengths, presence, UTF-8 and the exact payload boundary. Use `validate_frame` for a count, `index_frame_into` for a borrowed view or `try_decode` for field visits. Publish results only after the final visit succeeds.

Use `try_encode_into` for a single message or `try_prepare` for repeated selections. The latter is equivalent to `Template::try_prepare_compact`. With `delta` enabled, `try_encode_snapshot_into` also writes the checkpoint header in one pass. Supply one value for every field in ID order and use `Value::Missing` for an omitted optional field. Reordered pages and snapshots keep the Compact layout. Use General records for delta payloads.

```rust
# #[cfg(all(feature = "bindings", feature = "compact"))]
# {
use custom_serializer::{Compact, General, Limits, Record, Template, Value};

#[derive(Record, PartialEq, Debug)]
#[record(id = 418, version = 1)]
struct Key<'a> {
    #[field(id = 1, max_len = 40)]
    code: &'a str,
}

let template = Template::from_bytes(&General::encode::<Key>(&[])?)?;
let names = ["A3", "A5", "C9"];
let compact = template.compact();
let batch = compact.try_prepare(names.len(), Limits::portable(), |i, cells| {
    cells.push(Value::Text(names[i]))
})?;
let mut out = Vec::new();
batch.copy_selected_into(&[2, 0], &mut out)?;
assert_eq!(out, Compact::encode(&[Key { code: "C9" }, Key { code: "A3" }])?);
assert_eq!(compact.validate_frame(&out, Limits::portable())?, 2);
assert!(template.validate_frame(&out, Limits::portable()).is_err());
let retained = compact.prepare_owned_frame(out, Limits::portable())?;
assert_eq!(retained.len(), 2);
# }
# Ok::<(), custom_serializer::Error>(())
```

## Read a page from external storage

When an immutable store can verify byte ranges, persist the exact General or Compact frame and keep a [`RowDirectory`] in the application. Consume a prepared batch with `into_directory(source)` to reuse its offsets, or call `view().directory(source)` on a checked index to copy them. Either way the original frame can leave memory. The directory retains its schema header and four bytes per row. `allocated_bytes()` counts both buffers including spare capacity. Budget the source handle, storage metadata, cache, fetch result and output separately.

```rust
use custom_serializer::{General, Record};
#[derive(Record)]
#[record(id = 72, version = 1)]
struct Slot {
    #[field(id = 1)]
    stock: u32,
}

let batch = General::prepare(&[Slot { stock: 3 }, Slot { stock: 8 }])?;
// An immutable in-memory store stands in for a versioned object store.
let object = ("shelf A", 42_u64);
let stored = batch.as_bytes().to_vec();
let directory = batch.into_directory(object)?;
let mut page = Vec::new();
let allowed = Some(object);
directory.try_read_into(1..2, &mut page, |source, span| {
    if allowed.as_ref() != Some(source) || *source != object {
        return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into());
    }
    Ok::<_, Box<dyn std::error::Error>>(&stored[span])
})?;
assert_eq!(General::decode_one::<Slot>(&page)?.stock, 8);

// A reader that writes into caller storage can fill the payload directly.
directory.try_fill_into(0..1, &mut page, |source, span, payload| {
    if allowed.as_ref() != Some(source) || *source != object {
        return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into());
    }
    std::io::Read::read_exact(&mut &stored[span], payload)?;
    Ok::<_, Box<dyn std::error::Error>>(payload.len())
})?;
assert_eq!(General::decode_one::<Slot>(&page)?.stock, 3);
# Ok::<(), Box<dyn std::error::Error>>(())
```

The host must check current access to the selection and verify the source identity, revision, coordinates and bytes on every read. Replace the directory when the source changes. Protect the directory itself, since row lengths and counts can be sensitive. A short or long response fails. Substituting the same number of bytes from another object can pass length and decoding checks. Only use a store that guarantees the exact range you requested, including on cache hits.

`source_range(start..end)` gives a half-open byte range from the start of the bare frame. It skips the schema header. Both `try_read_into` and, with `delta`, `try_read_snapshot_into(stream, revision, rows, &mut page, fetch)` call the host once, including for an empty page. They reject bad positions and size limits before I/O. An error or unwind clears the output. Check the returned frame with the ordinary reader. Assign the snapshot stream to the exact authorized order of this page.

Use `try_read_into` when the store can return a slice, a `Cow<[u8]>` or a vector. The directory copies that result into the outgoing frame. Use `try_fill_into` or `try_fill_snapshot_into` when the store can write into the frame itself. These take the same arguments plus a third callback parameter, a zeroed slice of exactly the requested payload size. The header and snapshot prefix stay private. The host must fill every byte and return the number written, including zero for an empty page. A different count fails. This saves a temporary payload allocation for stores that support direct writes, at the cost of initializing the destination. Clearing a failed output resets its length and does not guarantee erasure of the allocation.

## Read large responses a row at a time

`rows::<T>(&frame)` validates the envelope first. It then decodes one record per call and borrows text or bytes from the frame. General, Fixed and Compact need no row vector. Columnar keeps one cursor per field. Use `rows_with_limits` to bound the whole frame while allowing just one record's worth of row storage. If you keep every result, your collection will still need memory for those records.

```rust
use custom_serializer::{FrameReader, General, Record};
#[derive(Record)]
#[record(id = 17, version = 1)]
struct Part<'a> {
    #[field(id = 1)]
    code: &'a str,
}
let frame = General::encode(&[Part { code: "A" }, Part { code: "B" }])?;
let mut input = FrameReader::new(frame.as_slice());
while let Some(mut parts) = input.next_rows::<Part>()? {
    let first = parts.next().transpose()?.map(|part| part.code);
    parts.finish()?; // Check the remaining rows before using the result.
    assert_eq!(first, Some("A"));
}
# Ok::<(), Box<dyn std::error::Error>>(())
```

A scan stops on its first error. `finish()` remembers that error and also checks an unread tail. A successful first read alone says nothing about later records. Dropping a scan skips validation of the unread tail. The final row is returned only after checking that all bytes have been consumed. Handle each result or use `finish()` before committing side effects.

`FrameReader` holds one complete CSF1 frame in a reusable buffer. It accepts a blocking `std::io::Read`, including short reads. Clean EOF between frames returns `None`. Truncation, invalid framing or an I/O error ends the stream. A value error in a fully framed message leaves the next frame available. Configure timeouts on the transport. Use `next_frame()` for raw bytes when routing different schemas. This checks lengths and basic framing only. Apply the required typed decoder and limits separately.

## Refresh a stable selection

With the `delta` feature, `Snapshot::encode` adds a stream and revision to a full frame. Use `Snapshot::decode(expected_stream, bytes)` to open it. Authorize the stream independently. A snapshot of a different selection is a new stream even if it happens to have the same number of records.

- A producer that knows all changed positions can retain just `snapshot.checkpoint()` and call `Delta::encode_changes(checkpoint, new_revision, &[(index, row)])`. Positions must be strictly increasing and zero-based. The resulting CSD1 message is identical to the one produced by comparing complete snapshots with these changes. Use `encode_changes_into` to keep the output allocation.
- A producer with two complete snapshots can call `next.encode_since(&base, budget, layout, limits)`. At or below the change budget this returns a delta. Above the budget it returns a complete CSS1 snapshot. Errors propagate, including when a delta would exceed the specified byte limit. Use the full encoder directly if recovery is needed.
- On receipt, `snapshot.refresh(&message)` accepts a delta for this exact base or a complete snapshot at a later revision. It returns `Refresh::Delta(count)` or `Refresh::Full`. Failed validation preserves every record and the previous revision. The original `apply` method still accepts only a delta.
- For repeated updates use `refresh_reusing(message, &mut spare, limits)`. Keep the staging vector private to the same stream. On success it holds displaced records. On failure it is empty. A receiver that misses an update can request a newer full snapshot. Never retry a rejected packet under a different codec.

Stream IDs and revisions are unsigned 64-bit values. Use a new stream before revision overflow. Revisions are monotonic within a stream and need not be consecutive.

### Check keys and totals before publication

The decoder knows positions. The application knows whether a particular field is a key. Use `refresh_checked` to check an independently approved target and inspect every proposed replacement before the first swap. The callback runs once for a valid update, including an empty delta. Decoding failures skip it. A full snapshot visits every row, while a delta only visits the supplied positions. The iteration borrows the current rows, staged replacements and original index bytes.

```rust
# #[cfg(feature = "delta")]
# {
use custom_serializer::{Delta, Error, Limits, Record, Snapshot};

#[derive(Record)]
#[record(id = 620, version = 1)]
struct Stock {
    #[field(id = 1)]
    key: u32,
    #[field(id = 2)]
    units: i64,
}

let mut current = Snapshot::new(8, 2, vec![Stock { key: 7, units: 15 }]);
let message = Delta::encode_changes(
    current.checkpoint(), 4, &[(0, Stock { key: 7, units: 12 })],
)?;
let approved_revision = 4;
let mut spare = Vec::new();
let mut proposed_total = 15_i128;
current.refresh_checked(&message, &mut spare, Limits::portable(), |update| {
    if update.target().revision != approved_revision {
        return Err(Error::SnapshotMismatch);
    }
    for (_, old, new) in update.changes() {
        if old.key != new.key {
            return Err(Error::Invalid("selection key"));
        }
        proposed_total += i128::from(new.units) - i128::from(old.units);
    }
    Ok(())
})?;
// Publish only after acceptance. Discard tentative state on error.
assert_eq!((current.revision(), proposed_total), (4, 12));
# }
# Ok::<(), custom_serializer::Error>(())
```

A rejected update preserves all current rows and clears the staging vector. External callback effects cannot be rolled back. Keep tentative changes private, recheck access before release and start a new authorized stream if membership or order changes.

### Keep a complete message ready after an update

For a receiver that also sends full pages, `Snapshot::prepare_with_limits` retains both typed rows and the General encoding. A delta encodes only the replacements. Equal widths let the batch overwrite those bytes directly. A longer or shorter row may move the rest of the page. A full recovery can arrive in any enabled layout and rebuilds the General bytes.

```rust
# #[cfg(feature = "delta")]
# {
use custom_serializer::{Delta, Error, Layout, Limits, Record, Snapshot};

#[derive(Record)]
#[record(id = 621, version = 1)]
struct Line {
    #[field(id = 1)]
    key: u32,
    #[field(id = 2)]
    quantity: i32,
}

let rows = vec![Line { key: 3, quantity: 7 }, Line { key: 5, quantity: 2 }];
let mut ready = Snapshot::new(19, 4, rows).prepare_with_limits(Limits::portable())?;
let update = Delta::encode_changes(
    ready.state().checkpoint(), 5, &[(1, Line { key: 5, quantity: 9 })],
)?;
let mut scratch = Vec::new();
ready.refresh_checked(&update, &mut scratch, |pending| {
    if pending.target().revision != 5 || pending.changes().any(|(_, a, b)| a.key != b.key) {
        return Err(Error::SnapshotMismatch);
    }
    Ok(())
})?;

let mut reply = Vec::new();
ready.message()?.write_into(&mut reply)?;
assert_eq!(reply, ready.state().encode(Layout::General)?);
assert_eq!(ready.state().revision(), 5);
# }
# Ok::<(), custom_serializer::Error>(())
```

The complete message must fit the original frame budget, even if the incoming delta fits on its own. Wait for success before publishing any host state. An error preserves both representations. Count the stored rows and four offset bytes per row against row storage. Also budget for the frame, child allocations, vector capacity, staged rows and the prepared patch. Sparse updates borrow positions directly from the validated delta. Inspect `ready.batch().allocated_bytes()` for the retained frame and offsets. Keep the records immutable and use deterministic adapters. If the host only needs typed state, plain `Snapshot` avoids this extra memory and preparation.

### Retain the incoming General bytes

When a receiver mostly forwards pages and inspects individual rows, enable `bindings` and `delta`. Open the authorized snapshot with a trusted template. The resulting `FrameSnapshot` owns a copy of the General frame and its offsets. It borrows the template. Opening checks the full message, including the last field of the last record. Reading through `batch().records` then applies typed conversions only where requested.

```rust
# #[cfg(all(feature = "bindings", feature = "delta"))]
# {
use custom_serializer::{Delta, Error, General, Layout, Limits, Record, Snapshot, Template};

#[derive(Record)]
#[record(id = 622, version = 1)]
struct Stock<'a> {
    #[field(id = 1, max_len = 40)]
    code: &'a str,
    #[field(id = 2)]
    units: i64,
}

let template = Template::from_bytes(&General::encode::<Stock<'_>>(&[])?)?;
let initial = Snapshot::new(3, 9, vec![
    Stock { code: "A", units: 5 }, Stock { code: "B", units: 6 },
]).encode(Layout::General)?;
let mut live = template.open_snapshot(3, &initial, Limits::portable())?;
let delta = Delta::encode_changes(
    live.checkpoint(), 12, &[(1, Stock { code: "B", units: 9 })],
)?;
let mut total = 11_i128;
live.refresh_checked(&delta, |proposed| {
    if proposed.target().revision != 12 {
        return Err(Error::SnapshotMismatch);
    }
    for change in proposed.changes::<Stock<'_>>()? {
        let (_, old, new) = change?;
        if old.code != new.code {
            return Err(Error::Invalid("key"));
        }
        total += i128::from(new.units) - i128::from(old.units);
    }
    if total != 14 {
        return Err(Error::Invalid("total"));
    }
    Ok(())
})?;
let last = live.batch().records::<Stock<'_>>()?.next_back().unwrap()?;
assert_eq!((last.code, last.units), ("B", 9));
let mut output = Vec::new();
live.message()?.write_into(&mut output)?;
assert_eq!(Snapshot::<Stock<'_>>::decode(3, &output)?.revision(), 12);
# }
# Ok::<(), custom_serializer::Error>(())
```

A delta must name the exact base. A complete recovery must use General, match the schema, stream and count, and carry a newer revision. The callback sees every supplied replacement on demand, including equal rows in a full recovery. It runs once for a valid empty delta. Verify all required application rules, adapters and authority before accepting any message. Keep tentative state private until success. A final size or allocation check can still reject the update. Rejecting an update preserves the prior bytes and checkpoint.

This path preserves the wire representation even if an adapter normalizes an input when converting it to a Rust record. Use the typed `PreparedSnapshot` when the outgoing bytes must reflect those conversions or recovery can use a different layout. For a relay, budget the retained bytes plus a temporary checked patch. A typed read charges its frame's offsets and one temporary record to the row storage limit. Reading old and new values at once can hold one such record for each frame. Budget child allocations, retained results and external storage separately.
