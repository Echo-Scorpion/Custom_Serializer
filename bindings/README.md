# Portable reference codecs

These implementations have no runtime package dependencies. The Python client requires Python 3.11 or later. The TypeScript module uses standard browser primitives, including `bigint`, `TextEncoder` and a strict `TextDecoder`. Node 24 or later runs the TypeScript tests directly. Both readers and writers are supported as reference implementations during this preview. The Rust library remains the performance target.

Use field IDs as dictionary or object keys. A missing key represents an omitted field. `None` or `null` represents a cleared field. Every field uses its declared type. Python floats must be `float`, opaque data must be `bytes` and 64-bit integers are ordinary Python integers. JavaScript uses `bigint` for both 64-bit integer kinds and revisions, `Uint8Array` for opaque bytes and `number` for other numeric kinds.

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
