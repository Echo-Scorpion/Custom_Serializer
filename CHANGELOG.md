# Changelog

## Source preview · 0.3.0

This preview preserves the v1 bytes. See [issue #5](https://github.com/Echo-Scorpion/Custom_Serializer/issues/5) for the read pipeline study.

- Prepare General and Compact batches once in Rust, Python and TypeScript. Copy a bounded page or snapshot in caller-specified order, including repeated positions. A checked row index also supports forwarding a selection.
- Use `template.compact()` in Rust to read, validate, index or write Compact using an existing schema. In Python, pass `layout=Layout.COMPACT` to `prepare`, `validate_frame` or `prepare_frame`. Install matching Python and optional native packages together. Native interface version 12 includes Compact reads, writes, snapshots and forwarding.
- Write Columnar frames directly from checked Rust slices, runtime templates or packed Python and TypeScript buffers. Existing readers accept the same v1 bytes.
- Pass `Layout.Compact` to TypeScript `prepare`, `validateFrame` or `prepareFrame` to use Compact explicitly. Forward selected rows from a checked frame without building JavaScript row objects.
- Compare checked forwarding and repeated pages with equally indexed JSON in Python and TypeScript. Run the [forwarding study](docs/pilot.md#isolate-forwarding-and-reuse) twice to check median and tail gains.
- Replace changed records in an immutable prepared batch. Determine the exact size of a selected frame or snapshot before writing it into a caller-owned slice.
- Borrow checked header fragments and row runs for vectored output. Select consecutive rows in constant time in Rust and retain a unit-step Python range without expanding its positions.
- Allow selected Python F64 fields to accept exactly representable integers in the interoperable range. The default remains strict. Use matching 0.3 packages for the optional native backend.
- Generate a single TypeScript object literal when every property is required or nullable. Regenerate the TypeScript module to use it. Records with optional fields still omit absent keys.
- Avoid allocating a temporary vector of column cursors for typed Rust batches up to 16 fields. Retained views still own their directories. General, Compact and Columnar reads can also use constant schema widths in the optimized header check.
- Decode dynamic General and Compact records of up to 16 fields with inline scratch storage in Rust. The row storage limit still applies to every nonempty frame.
- Reduce conversion and allocation on checked TypeScript reads and writes. Generated row constructors now consume checked fields in every layout. Existing generated clients can still use the same schema templates.
- Opt into a one-stream TypeScript receiver that recognizes an identical complete reply and protects retained rows and byte fields. Delta replay remains invalid.
- Use a Python receiver to accept exact repeats and copy independent row dictionaries for all or part of a verified snapshot.
- Approve named snapshots synchronously with `accept_checked` in Python or `acceptChecked` in TypeScript. Inspect the proposed replacements before advancing. Reuse the retained row sequence on an empty delta.
- Choose `codec.receiver(stream, sparse=True)` in Python to reduce copying when keeping large, mostly unchanged pages. The flat receiver stays the default. The [refresh study](docs/pilot.md#measure-checked-refreshes) includes both storage options for JSON and MessagePack as well.
- Compare Rust results with the fastest available format control in each process at both percentiles. The [offline report](docs/performance.md#inspect-two-studies-together) separates full replacements, deltas and adaptive fallbacks.
- Compare indexed reads and quantity scans with Postcard. The [benchmark report](docs/performance.md#current-rust-index-and-projection-controls) also adds streaming JSON for quantity scans and preserves older comparisons.
- Compare checked and trusted writers, packed column input and application approval costs with the [pilot](docs/pilot.md). The refresh study checks ordered keys and eight totals on each delivery.
- Send authorized page and snapshot selections to blocking Rust writers with bounded vectored I/O. Indexed reads now advance before running adapters, even when skipping backward.
- Retain a Rust row directory after releasing a General or Compact frame. Rebuild a page or snapshot with one verified range read from an application-owned store. A store that writes to caller memory can fill the payload directly.
- Compare the complete cost of accepting a known Rust delta with matched JSON and Postcard updates. Measure the effect of adjusting eight approved totals on each change.
- Compare paired Rust and client studies in one [offline report](docs/pilot.md#inspect-saved-evidence). Check median and p95 gains against the selected controls before rounding. Inspect first use, reuse and the cost of both deliveries for a refresh.

## Private preview · 0.2.0

This preview keeps the v1 frame and delta formats. See [issue #2](https://github.com/Echo-Scorpion/Custom_Serializer/issues/2) for the scope.

- Read concatenated frames and scan records under a one-record storage budget in all four layouts.
- Write only changed rows from a checkpoint, bound discovery by a change budget and recover from a skipped delta with a complete snapshot.
- Export named Python and TypeScript clients from a Rust record, including presence types and exact 64-bit values.
- Build installable private clients and select an optional native General codec for Python. Validate runtime schema templates and dynamic rows in Rust.
- Generate checked TypeScript row constructors and write native Python snapshots and updates without a temporary page.
- Index variable-width General and Compact frames and copy a checked row range without re-encoding values. See [issue #3](https://github.com/Echo-Scorpion/Custom_Serializer/issues/3).
- Play the inventory demo offline, exercise a real cross-language pipeline and verify matched JSON controls and repeated measurements.
- Compare individual and grouped reads with the same requests for each writer. See [the batching study](docs/batching.md) and [issue #4](https://github.com/Echo-Scorpion/Custom_Serializer/issues/4).
- Assemble a private distribution with Rust archives, client packages, checksums and a tested inventory replay.

## Private preview · 0.1.0

- Define versioned records with field IDs, adapters, explicit byte limits and semantic tags.
- Encode and decode General, Fixed, Compact and Columnar frames.
- Read text and bytes directly from a frame, reuse output capacity and inspect validated columns.
- Decode an exact one-record response without allocating a result vector in any layout.
- Write mapped records in one pass with General, Compact and Fixed, including fallible conversions.
- Compute fixed record widths at compile time and compare derived fields directly for delta discovery.
- Let applications limit the number of changes and choose a full response when discovery exceeds the budget.
- Refresh owned rows in place, index fixed slots and export a shared schema template.
- Use optional Serde support for bounded text and missing, null or supplied values.
- Select a layout from peer capabilities and upgrade older append-only schemas explicitly.
- Compare snapshots or supply a sorted list of replacements for atomic delta application.
- Reuse the owned fields of displaced rows when applying successive deltas.
- Check independent Python and TypeScript implementations against shared Rust frames.
- Reproduce the optional cross-language stress suite with a fixed seed.
- Build, benchmark and verify private source archives with Cargo and the project tools.
- Keep source ZIP checksums independent of the host compressor.

The draft format has no stability commitment until a version is released.
