# Performance

The target is at least 10× for each operation against a named baseline. Track each size and ownership model separately. Faster serialization alone cannot establish the time to query, transfer and display a page.

## Reproduction

```sh
python tools/bench.py --runs 5 --output target/study
python tools/bench.py --verify target/study
```

Install the locked dependencies first or omit `--offline` for the initial run. The default command creates a fresh directory under `target`. It retains compressed raw samples in `samples.csv.gz` and a machine-readable `summary.csv`. Verification recomputes the entire table. Use `--quick` for a short 200-row experiment. It is unsuitable for reporting a speed guarantee.

## Workload

The [benchmark](../benchmarks/src/main.rs) uses a synthetic inventory page of 1, 16, 200 or 4,096 records. Each row has 15 fields, including four bounded strings, UTF-8 text, a nullable quantity, finite fractional values, negative integers, a boolean and a 64-bit revision. The string contents require no JSON escaping, so both readers can borrow directly. These data fit each layout and round-trip exactly through the controls.

- **Write** allocates a new buffer and destroys it after the call. **Reuse** writes to an existing vector. JSON uses `serde_json::to_vec` and `serde_json::to_writer`.
- **Read** creates and drops a fresh vector of complete records. **Refresh** reuses a vector and its fields. Serde uses `Deserialize::deserialize_in_place` with the derive crate's `deserialize_in_place` feature and checks for trailing bytes. Both implementations get equivalent output ownership.
- **Borrowed** strings refer to the input. **Owned** strings remain usable independently of it. The control reads the corresponding Rust type.
- **Quantity scan** sums one column. JSON deserializes a projected record containing just that field. Columnar validates the full frame, builds a directory of borrowed slices and iterates the selected column. This comparison includes the different amounts of work the formats require for projection.

The test creates and verifies frames before timing. Each process rotates the case order and alternates direction. After six warmups it records 101 samples per case, or 51 for 4,096 rows. A one-row sample contains 96 calls and a 16-row sample contains eight. Larger batches use one call per sample. Outputs pass through `black_box`. Times include the codec work and normal result disposal. No database, transport, rendering or conversion from application models is timed.

The summary reports the median of the per-process medians. `p95_ns` is the median of per-process nearest-rank p95s. Ratios divide the JSON statistic by the corresponding binary statistic within each process before combining the ratios. The minimum and count of runs at or above 10× expose variability. All byte counts include headers and descriptors.
