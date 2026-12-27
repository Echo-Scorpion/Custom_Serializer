# Custom Serializer

Define a Rust record once and choose a binary layout per batch. Read it back as independent values or borrow directly from the frame.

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

## Layouts and access

| Layout | Best starting point | Trade-off |
| --- | --- | --- |
| General | Mixed rows and variable strings | Four bytes per variable length |
| Fixed | Records with known upper bounds | Reserves the full width even for nulls |
| Compact | Small integer values or payload budgets | More work for large values |
| Columnar | Scans and repeated reads of selected fields | An offset directory and per-column encoding |

Use borrowed `&str` and `&[u8]` fields to reference immutable input, or `String` and `Vec<u8>` to own a copy. Every layout also supports `encode_into` to reuse the caller's output capacity. A failed write clears the destination.

## Development

Use Rust 1.85 or newer. Run `cargo test --locked --workspace` from the repository root. Runtime code uses the standard library. The optional derive macro uses syn, quote and proc-macro2. General is always available. Enable additional layouts with Cargo features.

Read the [wire format](docs/format.md), [glossary](GLOSSARY.md) and [verification plan](docs/verification.md). The library is in private development. Publishing is disabled and an open-source license has yet to be chosen.
