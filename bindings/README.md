# Generated clients and portable codecs

These implementations have no runtime package dependencies. The Python client requires Python 3.11 or later. The TypeScript module uses standard browser primitives, including `bigint`, `TextEncoder` and a strict `TextDecoder`. Node 24 or later runs the TypeScript tests directly. Both readers and writers are supported as reference implementations during this preview. The Rust library remains the performance target.

Use names with the generated clients or field IDs with the lower-level codecs. A missing key represents an omitted field. `None` or `null` represents a cleared field. Every field uses its declared type. Python floats must be `float`, opaque data must be `bytes` and 64-bit integers are ordinary Python integers. JavaScript uses `bigint` for both 64-bit integer kinds and revisions, `Uint8Array` for opaque bytes and `number` for other numeric kinds.

## Generate typed imports

Enable the Rust `bindings` feature on the exporting build. A derived record supplies names in ascending field-ID order. Use `#[field(id = 1, client_name = "code")]` to keep a stable client name across a Rust rename. A manual implementation supplies `Record::FIELD_NAMES`. Each name must be unique and nonempty. Control characters, Unicode line and paragraph separators, `__proto__`, `constructor` and `prototype` are reserved. Names are absent from the wire.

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

```ts
import { codec } from "./part.ts";

// packet and update are the two Uint8Array messages from the sender.
const current = codec.open(884n, packet);
const next = current.refresh(update);
console.log(next.rows[0].quantity);
```

For a single frame, use `codec.encode(rows, layout)` and `codec.decode(frame)`. The default layout is General. Python takes a list or tuple of plain dictionaries. TypeScript takes an array of objects. Enable `exactOptionalPropertyTypes` when type-checking. Omit optional keys instead of supplying `undefined`. Both clients reject extra keys.

Keep a page's records and nested byte values immutable. Successful refreshes share unchanged records. A failed refresh leaves the old page in place. On a missed revision, request a newer full snapshot for the same authorized selection. Pass it through `current.refresh` to enforce the row count and revision. A new selection needs a new authorized stream. Both clients report incompatible revisions or streams as `SnapshotMismatch`. Never fall back to decoding damaged bytes as another format.

Run `python tools/clients.py --typecheck --stress` after installing TypeScript development dependencies. The command generates a temporary consumer, checks typed usage including invalid declarations, then compares accepted snapshots and rejection decisions across all three implementations.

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

## Compatibility

Both clients support all four binary layouts and can apply Rust-produced deltas to a known snapshot. They read strictly and leave schema migration and semantic adapter logic to the application. The portable limits are 64 MiB per frame, 8 MiB per value, 1,024 fields, 100,000 rows and 1,000,000 cells. The Rust application can use matching limits.

Run `python tools/interop.py` at the project root. It checks the current Rust emitter against [frozen vectors](../vectors/v1.txt), then exercises both clients with separate expected values. No network access is needed once Cargo dependencies are cached. Run `npm ci --ignore-scripts --prefix bindings/typescript` and add `--typecheck` to check TypeScript and formatting.

For a larger cross-language test, `python tools/interop.py --stress` also tries every bit position of the frozen frames and deterministic generated records. The [verification guide](../docs/verification.md) describes which inputs must be accepted and how readers are compared.

The frame is a data interchange format. It carries no identity proof, access decision or application-level validation. Bind each stream to the correct authorized session outside these codecs.
