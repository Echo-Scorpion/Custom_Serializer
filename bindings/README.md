# Generated clients and portable codecs

These implementations have no runtime package dependencies. The Python client requires Python 3.11 or later. The TypeScript module uses standard browser primitives, including `bigint`, `TextEncoder` and a strict `TextDecoder`. Node 24 or later runs the TypeScript tests directly. Both readers and writers are supported as reference implementations during this preview. The Rust library remains the performance target.

Use names with the generated clients or field IDs with the lower-level codecs. A missing key represents an omitted field. `None` or `null` represents a cleared field. Every field uses its declared type. Python expects `float` for floats by default, `bytes` for opaque data and ordinary integers for 64-bit integers. JavaScript uses `bigint` for both 64-bit integer kinds and revisions, `Uint8Array` for opaque bytes and `number` for other numeric kinds.

For a named F64 field that also receives small integers, call `amounts = codec.with_integer_inputs("quantity")`. This returns a new client. Only the listed F64 fields accept built-in integers from `-(2**53 - 1)` through `2**53 - 1`. Booleans, subclasses, strings, larger integers and nonfinite floats remain invalid. The wire value and decoded type are always binary64. Presence rules are unchanged. This avoids making a converted copy of each input dictionary. The option applies to all layouts, prepared batches, snapshots and changes. It survives `with_backend`. Call `amounts.with_integer_inputs()` to restore strict inputs. For financial quantities requiring exact decimal representation use a declared scaled-integer field with appropriate domain checks.

## Generate typed imports

Enable the Rust `bindings` feature on the exporting build. A derived record supplies names in ascending field-ID order. Use `#[field(id = 1, client_name = "code")]` to keep a stable client name across a Rust rename. A manual implementation supplies `Record::FIELD_NAMES`. Each name must be unique and nonempty. Control characters, Unicode line and paragraph separators, `prototype` and all built-in names on JavaScript’s `Object.prototype` (including `__proto__`, `constructor` and `toString`) are reserved. This prevents an omitted key from resolving to an inherited value. Use `client_name` to give such a field a portable alias. Names are absent from the wire.

```rust
let files = custom_serializer::Bindings::for_record::<Part>()?;
std::fs::write("part.py", files.python)?;
std::fs::write("part.ts", files.typescript)?;
```

Each module exports `Row` and `codec`. Both contain the same reviewed zero-row template. Regenerate and review the two files when the record changes. The client's types describe physical values. Conversion of tagged quantities or amounts is an application responsibility.

```python
from part import Row, codec

rows: list[Row] = [{"code": "0003-Ø", "quantity": 12}]
packet = codec.snapshot(884, 7, rows)
current = codec.open(884, packet)
update = codec.changes(current.checkpoint, 8, [(0, {"code": "0003-Ø", "quantity": 9})])
next_page = current.refresh(update)
assert next_page.rows[0]["quantity"] == 9
```

For repeated selections the Python producer can retain a General or Compact frame and row offsets. The default is General. Capture the entire source once. Positions are zero-based and follow the application's authorized order.

```python
batch = codec.prepare(rows)
assert batch.select([0]) == codec.encode(rows)
pages = batch.pages([0])
assert pages.frame(0, 1) == batch.select([0])
packet = pages.snapshot(884, 7, 0, 1)
assert packet == batch.snapshot(884, 7, [0])
patch = codec.prepare([{**rows[0], "quantity": 9}])
updated = batch.replaced([0], patch)
assert codec.open(884, updated.snapshot(884, 8, [0])).rows[0]["quantity"] == 9
assert pages.snapshot(884, 7, 0, 1) == packet
current = codec.open(884, packet)
delta = patch.changes(current.checkpoint, 8, [0], source_positions=[0])
assert current.refresh(delta).rows[0]["quantity"] == 9
```

For short text or small integers, compare Compact with General on your records. The selected layout applies to the entire prepared batch, every page and every full snapshot. Patch a Compact batch with another Compact batch. Use a General batch to produce a delta.

```python
from custom_serializer import Layout

compact = codec.prepare(rows, layout=Layout.COMPACT)
assert compact.layout == Layout.COMPACT
frame = compact.select([0])
assert frame == codec.encode(rows, Layout.COMPACT)
assert codec.validate_frame(frame, layout=Layout.COMPACT) == 1
relay = codec.prepare_frame(frame, layout=Layout.COMPACT)
assert relay.select([0]) == frame
packet = compact.pages([0]).snapshot(93, 1, 0, 1)
assert codec.open(93, packet).rows[0] == rows[0]
```

For an already prepared new revision with the same row count, `updated.changes(base, revision, positions)` reads the same positions it replaces. With a separate patch or reordered source, pass `source_positions` explicitly. For example, `[2, 0, 2]` identifies source values for destinations `[1, 3, 7]`. The targets must be strictly increasing. This copies the checked General records straight into the ordinary delta message. The sender must verify stream identity, schema, row keys, authorization and the complete change list.

`replaced` requires the same schema, layout and backend and one strictly increasing position per patch record. It allocates a new batch and copies all output bytes. Old pages stay attached to the old batch. Verify that the changed records still have the expected identities, update any derived totals and rebuild affected selections before serving the new revision. Prefer preparing the complete input when most records change.

Pass a list, tuple or range of positions. Descending positions and repeats are valid. Page bounds are strict half-open intervals. A page with `start > stop`, a negative position, a boolean or an out-of-bounds index raises `ValueError`. Keep inputs stable during preparation. Changing the original dictionaries afterwards has no effect on captured values. Invalidate the capture on a source change, recheck authorization before serving any page and assign each distinct page or authority its own stream. Avoid caching many selections without a memory budget.

Preparation visits all records even for a one-record request. Keep the ordinary encoder for one-off requests. The capture retains the encoded bytes and one four-byte offset per record, plus an initial offset in portable Python. In Python, use `batch.allocated_bytes` to charge both buffers, including native spare capacity. Count each retained batch in full. The count excludes the Python objects, allocator overhead and any separate page orders.

Use `codec.validate_frame(data)` in Python or `codec.validateFrame(data)` in TypeScript to check a complete frame and get its row count without retaining records or offsets. Both expect General by default. Request Compact with `layout=Layout.COMPACT` in Python or a second argument of `Layout.Compact` in TypeScript. A layout mismatch fails even when the schema matches. Python requires immutable `bytes`. TypeScript checks the supplied byte range synchronously and copies shared input for a stable read. The result describes only the bytes checked during the call. Mutating or reusing the input invalidates it. A General schema of required integers needs only exact header and length checks. All other schemas still require value or presence checks. These methods do not verify application labels, stream identity or access rights.

For a relay, pass a complete bare frame to `codec.prepare_frame(data)` in Python or `codec.prepareFrame(data)` in TypeScript. This checks the trusted schema and every field, including rows outside the next page, before returning a prepared batch. Python requires immutable `bytes`. The portable backend retains those bytes and the extension copies them. TypeScript copies the supplied `Uint8Array`, including a Node Buffer, so later mutations cannot change the result. The layout argument works the same way as for validation. Use the snapshot reader for complete snapshots and deltas to enforce stream and revision checks. Authorization still belongs to the application.

Use `batch.pages(range(start, stop))` to retain a consecutive order in constant space. For a one-off range, `batch.select(range(start, stop))` and `batch.snapshot(stream, revision, range(start, stop))` also avoid expanding positions. Checking two endpoints is constant time. Copying a page still costs time proportional to its byte length. Other reusable orders hold one machine word per position in the extension or a tuple of Python integer references in the portable client. Both paths enforce the portable frame limits and produce ordinary frames and snapshots readable by the existing TypeScript consumer.

```ts
import { codec } from "./part.ts";

// packet and update are the two Uint8Array messages from the sender.
const current = codec.open(884n, packet);
const next = current.refresh(update);
console.log(next.rows[0].quantity);
```

The TypeScript producer can prepare General or Compact rows. Use `pages()` to keep the source order without allocating an index per position. To reuse any other order, pass an array to `pages(positions)`. The client captures that array as four bytes per position. The batch holds its own encoded bytes and four bytes per boundary. Each result has independent storage.

```ts
const batch = codec.prepare(current.rows);
const selected = batch.pages([0, 0]);
const twice = selected.snapshot(885n, 1n, 0, 2);
console.assert(codec.open(885n, twice).rows.length === 2);
const patch = codec.prepare([{ ...current.rows[0], quantity: 9 }]);
const updated = batch.replaced([0], patch);
const delta = patch.changes(current.checkpoint, 8n, [0], [0]);
console.assert(current.refresh(delta).rows[0].quantity === 9);
```

Here the last two arrays give the destination positions and the corresponding source positions. For a complete, identically ordered next revision, `updated.changes(current.checkpoint, 8n, [0])` produces the same bytes. `replaced` checks the wire schema and shares storage when replacing none or all of the rows. Use `select(positions)` or `snapshot(stream, revision, positions)` when a new selection is needed only once.

To use Compact, pass `Layout.Compact` to each operation. Each call expects General when the layout is omitted. The reader compares the actual layout with your choice before recording offsets. Compact forwarding checks every variable-length integer for range and shortest encoding, including the last row. A replacement batch must match the original layout. Use a separate General batch for a delta that updates a Compact snapshot.

```ts
import { Layout } from "custom-serializer-reference";

const compact = codec.prepare(current.rows, Layout.Compact);
const frame = compact.select([0, 0]);
console.assert(codec.validateFrame(frame, Layout.Compact) === 2);
const relay = codec.prepareFrame(frame, Layout.Compact);
const packetCopy = relay.snapshot(886n, 1n, [1]);
console.assert(codec.open(886n, packetCopy).rows.length === 1);
```

Small TypeScript replacements can share the original dense frame and offsets. The batch keeps independent changed rows in a single table. Replacing the same row discards its earlier edit. The table holds at most 64 rows, at most one row in 32 and at most 64 KiB of row data. Larger edits or an accumulation of small edits rebuild the dense storage. These cutoffs are implementation details. Reading scattered positions after small edits can take more time. Old pages still return their original values.

Use `batch.allocatedBytes` to count the retained frame, row offsets and edited row buffers. This includes any shared allocation in full, even if several batches use it. It excludes JavaScript objects, map entries and separate page orders. Old values in shared storage can remain resident. Drop all batches and page handles when their authorization ends.

For repeated writes into storage you own, ask a page handle for the exact size or use an existing sufficiently large buffer.

```ts
const storage = new Uint8Array(selected.snapshotByteLength(0, 2));
const message = selected.snapshotInto(storage, 885n, 7n, 0, 2);
console.assert(codec.open(885n, message).rows.length === 2);
// Only reuse the buffer when the previous consumer is finished.
const frame = selected.frameInto(storage, 0, 1);
console.assert(frame.length === selected.frameByteLength(0, 1));
```

`frameInto` and `snapshotInto` return a plain `Uint8Array` view over the written prefix. Only that prefix belongs to the message. A larger destination keeps any previous trailing data. Send the returned view and keep the destination exclusive until delivery completes. Invalid ranges, invalid snapshot identifiers, byte limits and short destinations fail before writing. Use `frame` and `snapshot` for independently owned messages.

When an authorized page often arrives again in full, keep one TypeScript receiver for that stream.

```ts
const reader = codec.receiver(884n);
const first = reader.accept(packet);
const again = reader.accept(packet.slice());
console.assert(first === again);
const changed = reader.accept(update);
```

For wire validation alone, use `accept` for every message in the stream. A byte-identical repeat of the most recent complete snapshot can reuse the checked page. Any delta still needs the exact base revision. Accepting a delta retires the previous complete packet. Other complete packets must advance the revision and preserve the row count. Failures leave the prior state intact. The ordinary `refresh` method continues to reject repeats.

The receiver retains one complete packet while eligible and the current decoded rows. It freezes the rows and returns a fresh copy on each byte-field read. First use includes allocation and freezing. Compare that cost with the expected number of repeats. Drop the receiver when authority, membership, ordering or stream changes. Check request identity, freshness and permission on every delivery, including repeats. For a one-off reply, use `open`.

When Node exposes [`process.getBuiltinModule`](https://nodejs.org/api/process.html#processgetbuiltinmoduleid), the client uses [`Buffer.compare`](https://nodejs.org/api/buffer.html#static-method-buffercomparebuf1-buf2) to compare all bytes on an exact repeat. The portable path compares unaligned words and trailing bytes through standard browser APIs. Neither path uses a digest as a substitute for exact equality.

In Python, a receiver accepts immutable `bytes` and keeps the checked dictionaries private. Use `copy_rows()` when the application needs independent mutable results. A strict half-open range limits the number of copies. All fields in the packet are still validated before the first copy.

```python
reader = codec.receiver(884)
page = reader.accept(packet)
assert reader.accept(bytes(bytearray(packet))) is page
local = page.copy_rows(0, 1)
local[0]["quantity"] = 42
assert page.copy_rows()[0]["quantity"] == 12
newer = reader.accept(update)
assert newer.revision == 8
```

For a large page with frequent small changes, try `codec.receiver(884, sparse=True)` in Python. An update can share entire groups of unchanged rows. This is useful when the caller keeps several approved revisions or checks just the changed rows. Use the default when the first load or replacing most records dominates. The flag only changes private storage. It never requests a smaller response, relaxes validation or changes the packet. Both modes return fresh dictionaries from `copy_rows`.

Use one receiver per authorized stream and serialize calls to `accept`. Overlapping calls fail. A receiver retains at most one full packet for comparison and one current decoded snapshot. Keeping earlier returned pages alive also keeps their rows alive. Discard the receiver and any retained pages on a change of scope. Freshness and authorization checks belong to the caller on every read.

For a single frame, use `codec.encode(rows, layout)` and `codec.decode(frame)`. The default layout is General. Python takes a list or tuple of plain dictionaries. TypeScript takes an array of objects. Enable `exactOptionalPropertyTypes` when type-checking. Omit optional keys instead of supplying `undefined`. Both clients reject extra keys. Pass replacements as a list or tuple in Python and an array in TypeScript. Each entry is exactly one pair of an integer position and a complete row, in strictly increasing position order.

Keep a page's records and nested byte values immutable. Successful refreshes share unchanged records. A failed refresh leaves the old page in place. On a missed revision, request a newer full snapshot for the same authorized selection. Pass it through `current.refresh` to enforce the row count and revision. A new selection needs a new authorized stream. Both clients report incompatible revisions or streams as `SnapshotMismatch`. Never fall back to decoding damaged bytes as another format.

Run `python tools/clients.py --typecheck --stress` after installing TypeScript development dependencies. The command generates a temporary consumer, checks typed usage including invalid declarations, then compares accepted snapshots and rejection decisions across all three implementations.

### Check a candidate before retaining it

Use `accept_checked` in Python or `acceptChecked` in TypeScript for every delivery that needs application approval. These methods perform the usual wire checks first. A synchronous callback then receives the previous page, the proposed page and the positions supplied in the message.

| Message | Previous page | Positions |
| --- | --- | --- |
| First complete page | Python `None` or TypeScript `undefined` | Python `None` or TypeScript `null` |
| Newer complete page | Current page | Python `None` or TypeScript `null` |
| Exact repeat | Same object as the candidate | Empty sequence |
| Delta | Current page | Read-only sequence of sorted replacement positions, possibly empty |

A delta lists all supplied replacements, even when a new value equals the old one. Its revision always increases. A repeat keeps the revision. Freshness, selection identity and access still require a check on **every** delivery. Use the same stream only while the authorized selection and ordering remain stable.

In this one-row example the expected code, revision and quantity come from an independent application check. The first message supplies the initial value and the second supplies its replacement.

```python
checked = codec.receiver(884)

def verify_part(old, candidate, positions):
    if len(candidate) != 1 or candidate.stream != 884:
        return False
    expected = {7: 12, 8: 9}.get(candidate.revision)
    if expected is None:
        return False
    rows = candidate.copy_rows(0, 1)
    return rows[0]["code"] == "0003-Ø" and rows[0]["quantity"] == expected

approved = checked.accept_checked(packet, verify_part)
revised = checked.accept_checked(update, verify_part)
assert approved.revision == 7 and revised.revision == 8
```

```ts
const checked = codec.receiver(884n);
const expected = new Map([[7n, 12], [8n, 9]]);
for (const message of [packet, update]) {
  const approved = checked.acceptChecked(message, (old, page, positions) => {
    const amount = expected.get(page.revision);
    return page.stream === 884n && page.rows.length === 1 &&
      amount !== undefined && page.rows[0].code === "0003-Ø" &&
      page.rows[0].quantity === amount;
  });
  console.log(approved.revision);
}
```

For larger pages check every key and recompute totals on a complete page. For a delta, compare the keys at each supplied position and adjust a **temporary** total by subtracting each old contribution and adding the new one. In Python, `copy_rows(i, i + 1)` limits a copy to one record. Compare the result with an independently approved target before returning true. Recheck the live request and authority before publication.

Only a literal boolean true approves the proposal. A rejection, exception or nested call that fails leaves the prior page and repeat packet available. A malformed or incompatible message never invokes the callback. Do not publish a proposal or mutate application state inside the callback. Commit application changes only after the method returns successfully. The receiver cannot undo external side effects.

A flat page copies references to unchanged records on a partial update. With `sparse=True`, Python divides pages of 128 rows or more into groups of 64. A small change copies the directory and affected groups. Smaller pages stay flat. At one eighth of the rows changed or more, the receiver rebuilds the groups. These thresholds are internal choices. An empty delta can reuse the receiver's immutable row sequence and advance the revision. When every position changes, the checked replacements already form a complete page. Both cases still require approval. TypeScript freezes the replacement rows and shares the other frozen rows with the previous page. Python keeps the dictionaries private. A single-row `copy_rows` call still returns a fresh list and dictionary. Charge the full first page, repeat comparison, application checks, retained pages and any requested copies when comparing performance.

## Export the schema once

A template is an empty General frame. Produce it from the actual Rust record during your build and distribute it with the receiving application. The template contains the schema ID, version, field IDs, kinds, modes, bounds and semantic tags. It contains no business data or field names. The same template works for all four layouts.

```rust
let template = custom_serializer::General::encode::<Part>(&[])?;
std::fs::write("part-v1.csf", template)?;
```

In Python use `Schema.from_template(Path("part-v1.csf").read_bytes())`. In TypeScript use `schemaFromTemplate(bytes)`. Package a reviewed template with each client and match incoming frames against it. Never use a frame supplied by an untrusted sender to decide which schema that sender may use. The explicit definitions below show the equivalent setup for clients that cannot import a template.

## Python

Run from `bindings/python` or add it to your import path.

```python
from custom_serializer import Field, Kind, Layout, Schema, encode, decode

parts = Schema(17, 1, (
    Field(1, Kind.TEXT, max_len=24),
    Field(2, Kind.I32),
))
frame = encode(parts, [{1: "0003-Ø", 2: 12}], Layout.GENERAL)
assert decode(parts, frame) == [{1: "0003-Ø", 2: 12}]
```

### Write packed Python columns

Use `codec.encode_columns` when the source already supplies immutable buffers. This example uses the `parts` schema above.

```python
from struct import pack
from custom_serializer import ColumnInput, NamedCodec

codec = NamedCodec(encode(parts, []), ("code", "quantity"))
columns = (
    ColumnInput(1, Kind.TEXT, "0003-ØA".encode(), offsets=pack("<3I", 0, 7, 8)),
    ColumnInput(2, Kind.I32, pack("<2i", 12, -1)),
)
frame = codec.encode_columns(2, columns)
assert codec.decode(frame) == [
    {"code": "0003-Ø", "quantity": 12},
    {"code": "A", "quantity": -1},
]
```

Pass a list or tuple in field ID order. Values, tags and offsets must be exact `bytes` objects. Pack only present values using little-endian wire types, including binary floats. The schema supplies any application tag. Text and byte columns use one u32 byte offset per present value plus the initial zero. The final offset must equal the buffer length. Other kinds omit offsets. To distinguish missing, null and present rows on an optional column use `tags=bytes([0, 1, 2])` and supply just the last value. With no tags, supply one value per row.

The output owns a complete Columnar frame. Keep the source revision, ordering and authorization consistent across columns. This writes a single frame without retaining a row index or a revision. Charge the cost of packing, copying mutable inputs and converting units if your source supplies dictionaries. Existing row writers remain available.

## TypeScript

```ts
import { decode, encode, Kind, Layout } from "./index.ts"

const parts = {
  id: 17, version: 1,
  fields: [{ id: 1, kind: Kind.Text, maxLen: 24 }, { id: 2, kind: Kind.I32 }],
}
const frame = encode(parts, [{ 1: "0003-Ø", 2: 12 }], Layout.General)
const rows = decode(parts, frame)
```

### Write packed TypeScript columns

For the same `parts` schema, a generated or handwritten named codec can consume little-endian `Uint8Array` views directly.

```ts
import { NamedCodec, type ColumnInput } from "./index.ts"

const codec = new NamedCodec(encode(parts, []), ["code", "quantity"])
const quantities = new Uint8Array(8)
const view = new DataView(quantities.buffer)
view.setInt32(0, 12, true)
view.setInt32(4, -1, true)
const columns: ColumnInput[] = [
  {
    fieldId: 1,
    kind: Kind.Text,
    values: new TextEncoder().encode("0003-ØA"),
    offsets: Uint8Array.of(0,0,0,0, 7,0,0,0, 8,0,0,0),
  },
  { fieldId: 2, kind: Kind.I32, values: quantities },
]
const packed = codec.encodeColumns(2, columns)
```

Pass an array with one entry per schema field in order. Each entry has its own `fieldId`, `kind` and `values`. Omit unused properties. Supply `offsets` for text and bytes only, with an initial zero and one little-endian u32 end per **present** value. Count encoded bytes. Empty values repeat the previous end. A boundary inside a UTF-8 sequence is invalid. Scalars are tightly packed with finite floats and one byte per boolean (0 or 1).

Omit `tags` if every row has a value. Otherwise supply a byte per row. A 0 means absent (optional fields only), 1 means null (nullable or optional fields), and 2 consumes the next value. For example, `tags: Uint8Array.of(0, 1, 2)` consumes only one value. The schema supplies application tags. Convert to the declared units before writing.

The call borrows ordinary buffers synchronously and returns an independent Columnar frame. Detached buffers fail. Each shared view is copied before its bytes are checked. Hold a stable, authorized revision in the same order across all columns for the whole call. Copies of different views cannot guarantee this. Include conversion and synchronization costs when comparing against row writers.

## Compatibility

Both clients support all four binary layouts and can apply Rust-produced deltas to a known snapshot. They read strictly and leave schema migration and semantic adapter logic to the application. The portable limits are 64 MiB per frame, 8 MiB per value, 1,024 fields, 100,000 rows and 1,000,000 cells. The Rust application can use matching limits.

Run `python tools/interop.py` at the project root. It checks the current Rust emitter against [frozen vectors](../vectors/v1.txt), then exercises both clients with separate expected values. No network access is needed once Cargo dependencies are cached. Run `npm ci --ignore-scripts --prefix bindings/typescript` and add `--typecheck` to check TypeScript and formatting.

For a larger cross-language test, `python tools/interop.py --stress` also tries every bit position of the frozen frames and deterministic generated records. The [verification guide](../docs/verification.md) describes which inputs must be accepted and how readers are compared.

The frame is a data interchange format. It carries no identity proof, access decision or application-level validation. Bind each stream to the correct authorized session outside these codecs.

## Build and install the clients locally

Use a dedicated Python 3.13 environment for the commands below. The portable Python module needs no runtime dependency. The native General codec is a separate optional package for the CPython version and platform that build it. Rust, a linker, Node 24 and npm are required to build and test the complete set.

```sh
python -m pip install --only-binary=:all: setuptools==84.2.1 wheel==0.48.0 packaging==26.4 maturin==1.17.1
npm ci --ignore-scripts --prefix bindings/typescript
python tools/client_packages.py --native --stress
python tools/client_packages.py --native --verify
```

Omit `--native` on both commands to build the two portable packages. The tool creates a new `dist/clients-0.3.0` directory after verifying the file inventory, installing the packages into a temporary application and comparing the generated clients with Rust. Use `--output` for another destination. Use `--offline` with a populated Cargo cache, including `cargo fetch --locked --manifest-path bindings/native/Cargo.toml`. The clean build uses the locked native workspace and the pinned TypeScript compiler.

Install the exact wheel filenames for your platform with `python -m pip install --no-index --no-deps` followed by the paths. Install the JavaScript package with `npm install --ignore-scripts ./dist/clients-0.3.0/custom-serializer-reference-0.3.0.tgz`. It exports ECMAScript modules and declarations. The generated TypeScript file imports that package by name.

Python's `codec.backend` reports the selected implementation. When installed, the matching native package handles General and Compact reads, writes, snapshots, validation and preparation for named records. `codec.with_backend("portable")` and `codec.with_backend("native")` request a specific implementation. An unavailable required extension fails at import. An incompatible installed extension or invalid message is an error and never triggers a second decoder. Fixed and Columnar row operations use the portable codec. The optional extension also handles `encode_columns` directly. Install matching 0.3 packages with native interface version 12. Pass `bytes` for native reads and plain Python dictionaries containing built-in values for row writes.

The extension compiles a trusted template into an ordered field list. It writes borrowed text and bytes into the output frame before releasing Python objects. Already ordered keys need no second lookup. A reordered or omitted key switches the rest of that row to checked name lookup. Each call returns independent bytes, and the codec retains a reusable output allocation. The reader stages Python dictionaries until the whole frame succeeds. The Rust `Template` interface is also available directly to other language adapters with the `bindings` feature. It validates the wire kinds, bounds and presence rules. An adapter must preserve application semantics associated with tags.

Packaging uses [PyO3](https://pyo3.rs/v0.28.3/building-and-distribution.html), [Maturin](https://www.maturin.rs/distribution.html) and [npm pack](https://docs.npmjs.com/cli/v11/commands/npm-pack). The native build [remaps source paths](https://doc.rust-lang.org/rustc/remap-source-paths.html). The package tool retains the CycloneDX dependency inventory, replaces local checkout references with crate identities and regenerates the [wheel file inventory](https://packaging.python.org/en/latest/specifications/binary-distribution-format/).
