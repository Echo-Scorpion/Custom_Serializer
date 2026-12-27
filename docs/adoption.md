# Trying a typed page in an existing application

Start with a read-only response that already has a stable schema and an established baseline. Keep the existing route available. The [example](../examples/workflow.rs) uses two synthetic parts and requires no application, database or network.

## 1. Agree on the values

Give the record and every field an explicit identifier. Decide whether each field can be missing or null. Preserve codes, leading zeroes, scale and exact labels on every route. An exact amount can be text or an integer with a mutually agreed scale and tag. An application adapter must enforce its conversion without silent rounding. Do not infer a fixed bound from the longest value in a sample.

Export the [schema template](../bindings/README.md#export-the-schema-once) with the consuming application. Check the existing JSON contract and the typed schema against the same synthetic cases, including an empty page, empty text, Unicode, null, zero and the largest supported values.

## 2. Select a layout

Exchange the supported schema IDs, versions and layouts outside the frame. On a matching schema, choose once for the batch. Use General as a starting point. For repeated column access measure Columnar. For indexing individual records choose Fixed only when every field has a real bound. For a byte budget measure Compact with the actual distribution of integers.

If there is no shared supported schema or layout, choose a previously agreed fallback before sending the response. Reject a malformed binary frame. Reinterpreting it as JSON or silently trying different layouts could conceal a protocol error.

## 3. Choose ownership deliberately

| Caller need | Starting API | Lifetime |
| --- | --- | --- |
| Read while holding a received buffer | `decode::<Part>(&bytes)` with `&str` fields | Keep bytes unchanged while borrowing |
| Require a single complete record | `decode_one::<Part>(&bytes)` | Returns one record directly. Zero or multiple records are errors. |
| Replace the data on a refresh | `decode_into(&bytes, &mut rows)` with owned fields | A failed refresh empties the destination |
| Preserve the old page on any failure | Decode into a second vector and swap after validation | Keep previous values until success |
| Keep small strings without per-string allocation | `BoundedText<N>` | Store up to N UTF-8 bytes in each record |
| Convert records while encoding | `General::encode_iter(records.iter().map(convert))` | The iterator must report an exact length |
| Reject values outside the wire range | `General::try_encode_iter(records.iter().map(checked_conversion))` | Return the original error and stop at the first failed row |
| Apply changes to a stable selection | `Snapshot::apply` | Borrowed rows may refer to the original frame and later patches |

Row projection also works with Fixed and Compact. Columnar revisits the input and requires a slice. Use a reusable destination to reduce allocations. A cleared vector can retain capacity. Clearing its length does not erase private data from memory.

## 4. Enforce limits and ownership

Set the row, field, cell, value, storage and frame limits from the application contract. Check the total transport length before reading a whole body into memory. Authenticate the sender and keep the selection bound to its authorized session. A numeric stream ID has no authentication properties. Issue a fresh snapshot after a selection, permission or ordering change. Do the same after a stale delta, a gap that cannot be replayed, or any disagreement about the base revision.

## 5. Limit the number of changes

When change positions are unavailable, `Delta::encode_if_sparse(&base, revision, &rows, max_changes)` compares fields in ID order. A result of `Some(patch)` means the patch fits the change budget. Apply it atomically with `Snapshot::apply`. A result of `None` means another row changed after that budget was reached. Encode and validate the complete page on the agreed route. The decision can stop before examining the remaining rows. A schema error, bad base or failed conversion is an error, separate from the cutoff.

Choose the cutoff with representative measurements of both the writer and the receiver. Fewer changes can still be expensive if finding them requires a scan. A complete, already available list can use `encode_known`. When a full page replaces a snapshot, carry the stream and revision in the application's existing response metadata. The frame itself does not carry snapshot identity. Keep the previous page until success if a failed replacement must leave the old view intact.

Try `python tools/bench.py --sweep` to measure changes near the beginning, across the page and near the end. It checks the full page, automatic discovery, known positions and a capped strategy on the same data. Each row in the summary includes payload size. Measure network cost separately.

### Reuse replacement storage

For a long-lived page with owned strings, keep a second vector for just the changed rows. Start with an empty vector and use it again on the next patch. This saves allocations when repeated patches need similar amounts of storage.

```rust
// Keep this vector with the page for the lifetime of the stream.
let mut spare = Vec::new();
for patch in incoming {
    let count = page.apply_reusing_with_limits(&patch, &mut spare, limits)?;
    assert_eq!(count, spare.len());
}
```

All replacements are decoded and validated before the first swap. On success the spare vector contains the old rows in increasing position order. On error it is empty and the page retains its rows and revision. A valid empty patch advances the revision and empties the vector. The row storage limit applies to the incoming replacements. Include the page, the spare vector and retained allocations in the application's memory budget.

The spare rows may hold private values. Keep the vector within the original authorization scope and drop it when the stream ends. For borrowed records both the page and the spare rows can retain references into older frames. Use `apply` to release displaced rows immediately.

## 6. Check impact at the application boundary

Compare equivalent requests against the current route and an optimized alternative. Include model validation, projection, framing, transport, client decoding and the first correct display. Check errors, cancellation, stale pages, supported older clients and peak memory. Collect medians and tail latency across repeated runs. Roll out behind an application-level switch only after equivalence and latency are verified. Keep the existing contract available for clients that cannot negotiate the new route.

The [benchmark suite](performance.md) isolates codec work. A successful library benchmark cannot establish the speed of an installed application.
