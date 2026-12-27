# Performance

The target is at least 10× for each operation against a named baseline. Track each size and ownership model separately. Faster serialization alone cannot establish the time to query, transfer and display a page.

## Reproduction

```sh
python tools/bench.py --runs 5 --output target/study
python tools/bench.py --verify target/study
```

The Rust dependencies use the workspace lockfile. Add `--offline` once they have been fetched. The default command creates a fresh directory under `target`. It retains compressed raw samples in `samples.csv.gz` and a machine-readable `summary.csv`. Verification recomputes the entire table. Use `--quick` for a short 200-row experiment. It is unsuitable for reporting a speed guarantee.

## Workload

The [benchmark](../benchmarks/src/main.rs) uses a synthetic inventory page of 1, 16, 200 or 4,096 records. Each row has 15 fields, including four bounded strings, UTF-8 text, a nullable quantity, finite fractional values, negative integers, a boolean and a 64-bit revision. The string contents require no JSON escaping, so both readers can borrow directly. These data fit each layout and round-trip exactly through the controls.

- **Write** allocates a new buffer and destroys it after the call. **Reuse** writes to an existing vector. JSON uses `serde_json::to_vec` and `serde_json::to_writer`.
- **Read** creates and drops a fresh vector of complete records. **Refresh** reuses a vector and its fields. Serde uses `Deserialize::deserialize_in_place` with the derive crate's `deserialize_in_place` feature and checks for trailing bytes. Both implementations get equivalent output ownership.
- **Borrowed** strings refer to the input. **Owned** strings use independent `String` allocations. **Inline** strings have capacities of 16, 48, 16 and 8 UTF-8 bytes. All readers produce the corresponding Rust type.
- **Convert and write** starts from the same storage model with owned strings and scaled integers. It builds a projected vector, checks integer narrowing and encodes that vector. **Stream and write** performs the identical conversion through an exact-length iterator. JSON and Postcard use Serde's `collect_seq`. The three row layouts use `encode_iter`. Columnar needs several passes and has no streaming case.
- **Quantity scan** sums one column. JSON deserializes a projected record containing just that field. Columnar validates the full frame, builds a directory of borrowed slices and iterates the selected column. This comparison includes the different amounts of work the formats require for projection.

The test creates and verifies frames before timing. Each process rotates the case order and alternates direction. After six warmups it records 101 samples per case, or 51 for 4,096 rows. A one-row sample contains 96 calls and a 16-row sample contains eight. Larger batches use one call per sample. Outputs pass through `black_box`. Times include the codec work and normal result disposal. Only the two explicit conversion cases include model projection. No database, transport or rendering is timed.

The additional binary control is [Postcard 1.1.3](https://docs.rs/postcard/1.1.3/postcard/). It uses a fresh vector or a reusable slice for writes. Both reading paths check for a trailing remainder. It uses the already agreed Rust types without carrying the CSF1 field descriptors. `postcard_x` compares the Postcard median to the row's median within each process. A value below one means Postcard was faster. Only the column scan omits that control.

The summary reports the median of the per-process medians. `p95_ns` is the median of per-process nearest-rank p95s. Ratios divide the JSON statistic by the corresponding binary statistic within each process before combining the ratios. The minimum and count of runs at or above 10× expose variability. All byte counts include headers and descriptors.
