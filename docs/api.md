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
