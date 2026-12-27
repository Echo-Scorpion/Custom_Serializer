# Performance

The target is at least 10× for each operation against a named baseline. Track each size and ownership model separately. Faster serialization alone cannot establish the time to query, transfer and display a page.

## Results on the development laptop

**The across-the-board 10× goal remains open.** On the synthetic 200-row page, General wrote fresh frames **11.10× / 11.42×** as fast as Serde JSON and decoded borrowed rows **12.86× / 13.16×** as fast. Decoding into fresh strings reached 4.16× / 4.06×. Refreshing existing strings reached 11.11× / 11.28×. The two figures in each pair are from the **primary / repeat** studies.

[Primary table](measurements/primary/summary.csv) · [Repeat table](measurements/repeat/summary.csv) · [Primary samples](measurements/primary/samples.csv.gz) · [Repeat samples](measurements/repeat/samples.csv.gz)

### How often did we meet 10×?

Each row counts comparisons against the equivalent JSON operation. The first threshold column counts cases whose typical result cleared 10× in both studies. The next counts those that did so in **every** individual process. The last column applies the same test to the 95th percentile. The count excludes Postcard, the JSON baseline and the two copy controls.

| Comparisons | Total | Both study medians ≥10× | All ten run medians ≥10× | All ten p95s ≥10× |
| --- | ---: | ---: | ---: | ---: |
| 1 row | 56 | 2 | 2 | 1 |
| 16 rows | 56 | 42 | 38 | 23 |
| 200 rows | 56 | 46 | 32 | 19 |
| 4,096 rows | 56 | 41 | 34 | 13 |
| All codec operations | 224 | 131 | 106 | 56 |
| Page updates, separate study group | 44 | 30 | 28 | 23 |

These operations share code, input data and one machine. The counts cannot predict the percentage of real requests that will meet the target.

### General with borrowed strings

These use a fresh output vector in both directions. Small frames pay for their header and 15 field descriptors on each call.

| Rows | General bytes | JSON bytes | Write vs JSON | Read vs JSON |
| --- | ---: | ---: | ---: | ---: |
| 1 | 293 | 234 | 4.25× / 4.29× | 6.72× / 6.74× |
| 16 | 1,894 | 3,918 | 15.06× / 15.22× | 14.11× / 14.17× |
| 200 | 21,363 | 49,681 | 11.10× / 11.42× | 12.86× / 13.16× |
| 4,096 | 433,666 | 1,029,941 | 13.67× / 13.70× | 14.62× / 14.06× |

### All four layouts with borrowed strings at 200 rows

The JSON page is 49,681 bytes. Postcard uses 15,777 bytes. Gains against Postcard are smaller, and values below one favor Postcard. Each reader produces a fresh vector of records with text borrowed from the input.

| Layout | Bytes | Write vs JSON | Read vs JSON | Write vs Postcard | Read vs Postcard |
| --- | ---: | ---: | ---: | ---: | ---: |
| General | 21,363 | 11.10× / 11.42× | 12.86× / 13.16× | 2.19× / 2.21× | 1.95× / 1.93× |
| Fixed | 33,804 | 13.16× / 13.08× | 12.77× / 12.39× | 2.53× / 2.51× | 1.87× / 1.82× |
| Compact | 15,979 | 10.68× / 10.77× | 11.11× / 11.44× | 2.08× / 2.08× | 1.66× / 1.62× |
| Columnar | 21,427 | 10.11× / 10.15× | 10.16× / 11.03× | 1.93× / 1.95× | 1.49× / 1.62× |

### Ownership, conversion and variability at 200 rows

The two time columns show the median elapsed time per page in microseconds. The lowest run is the smallest median gain in either series. The p95 gain compares the respective tail times.

| Operation | Time in µs | JSON in µs | Median gain | Lowest run | p95 gain |
| --- | ---: | ---: | ---: | ---: | ---: |
| General write | 9.90 / 9.50 | 108.20 / 108.60 | 11.10× / 11.42× | 10.90× | 11.05× / 11.32× |
| General read | 13.10 / 12.90 | 173.60 / 169.80 | 12.86× / 13.16× | 12.67× | 11.83× / 12.28× |
| General read into fresh strings | 64.50 / 62.30 | 266.70 / 254.10 | 4.16× / 4.06× | 3.95× | 4.22× / 4.34× |
| General refresh existing strings | 18.00 / 14.30 | 181.40 / 161.30 | 11.11× / 11.28× | 10.08× | 11.28× / 11.17× |
| General read into inline text | 20.20 / 19.80 | 200.20 / 195.90 | 9.90× / 10.09× | 9.08× | 9.46× / 9.63× |
| Fixed read into inline text | 19.90 / 19.20 | 200.20 / 195.90 | 10.06× / 10.04× | 8.71× | 9.10× / 9.47× |
| General convert and write | 16.50 / 11.50 | 168.20 / 149.90 | 10.36× / 11.01× | 4.38× | 6.63× / 8.26× |
| General stream and write | 10.40 / 10.20 | 110.50 / 110.60 | 10.63× / 10.84× | 9.94× | 9.91× / 10.21× |
| Columnar quantity scan | 10.00 / 10.20 | 120.30 / 122.20 | 12.16× / 11.98× | 11.64× | 10.95× / 11.08× |

Cloning 200 prebuilt owned records took **47.20 / 45.50 µs**. Decoding a General frame into fresh owned records took 64.50 / 62.30 µs. Each result creates 800 new strings. Reusing those strings reduced the General refresh to 18.00 / 14.30 µs. For a single record the whole job is small. Even copying its already encoded General frame into a fresh buffer took 0.058 / 0.056 µs, compared with 0.111 / 0.108 µs to encode it and 0.463 / 0.466 µs for JSON.

### Repeated requests for an owned 200-row page

These measurements include the sender and receiver. The JSON control replaces the whole page in place. With one change, the patch is 342 bytes and the full General frame is 21,363 bytes. With all rows changed, the patch grows to 22,199 bytes. Sending a full page also allows the recipient to reuse existing strings.

| Response strategy | No changes, µs | One change, µs | All changed, µs | One change vs JSON | All changed vs JSON |
| --- | ---: | ---: | ---: | ---: | ---: |
| Full JSON | 282.60 / 277.30 | 294.40 / 278.20 | 306.70 / 284.10 | 1.00× / 1.00× | 1.00× / 1.00× |
| Full Postcard | 42.60 / 40.70 | 43.70 / 39.50 | 45.10 / 40.70 | 6.85× / 7.12× | 6.77× / 6.98× |
| Full General | 25.30 / 24.30 | 27.80 / 23.80 | 25.50 / 23.90 | 11.05× / 11.71× | 11.43× / 11.86× |
| Find changes | 12.30 / 12.10 | 13.50 / 12.80 | 87.50 / 81.60 | 21.32× / 21.73× | 3.47× / 3.48× |
| Known positions | 0.300 / 0.300 | 0.900 / 0.800 | 78.60 / 73.70 | 307.33× / 332.63× | 3.92× / 3.88× |
| Limit of 25 changes | 12.60 / 12.10 | 14.10 / 13.10 | 28.50 / 25.50 | 20.66× / 21.24× | 10.69× / 11.12× |

A known change list is valuable only if the application already has one. It must be complete and apply to the same selection, revision and access scope. Use a full response after a selection change. When discovering changes, measure the cutoff on representative pages. See the [adoption guide](adoption.md).

### Scope and repeatability

The [code measured](https://github.com/Echo-Scorpion/Custom_Serializer/tree/94b62eec0db12625fd08902ef6459c9d15e83e3c) used Rust 1.93.0 on Windows x64, an AMD Ryzen 7 7840HS, the workspace release profile with thin LTO and one code generation unit, Serde 1.0.228, serde_json 1.0.149 and Postcard 1.1.3. Each study used five processes and 182,820 timed samples across 414 cases. This was a shared laptop with background activity and intermittent memory pressure. Scheduling, allocation and timer resolution affect individual measurements. The samples support a local comparison. Production latency, transport, database time and rendering require separate application measurements.

## Reproduction

```sh
python tools/bench.py --runs 5 --output target/study
python tools/bench.py --verify target/study
python tools/bench.py --compare docs/measurements/primary docs/measurements/repeat
```

The Rust dependencies use the workspace lockfile. Add `--offline` once they have been fetched. The default command creates a fresh directory under `target`. It retains compressed raw samples in `samples.csv.gz` and a machine-readable `summary.csv`. Verification recomputes the entire table. The comparison command checks both tables, pairs cases by layout, ownership, operation and size, and counts gains from unrounded ratios. Use `cargo test --locked -p serializer-bench` to check the data and implementations without a release build. Use `--quick` for a short 200-row experiment. It is unsuitable for reporting a speed guarantee.

## Workload

The [benchmark](../benchmarks/src/main.rs) uses a synthetic inventory page of 1, 16, 200 or 4,096 records. Each row has 15 fields, including four bounded strings, UTF-8 text, a nullable quantity, finite fractional values, negative integers, a boolean and a 64-bit revision. The string contents require no JSON escaping, so both readers can borrow directly. These data fit each layout and round-trip exactly through the controls.

- **Write** allocates a new buffer and destroys it after the call. **Reuse** writes to an existing vector. JSON uses `serde_json::to_vec` and `serde_json::to_writer`.
- **Read** creates and drops a fresh vector of complete records. **Refresh** reuses a vector and its fields. Serde uses `Deserialize::deserialize_in_place` with the derive crate's `deserialize_in_place` feature and checks for trailing bytes. All implementations produce the same ownership model.
- **Borrowed** strings refer to the input. **Owned** strings use independent `String` allocations. **Inline** strings have capacities of 16, 48, 16 and 8 UTF-8 bytes. All readers produce the corresponding Rust type.
- **Convert and write** starts from the same storage model with owned strings and scaled integers. It builds a projected vector, checks integer narrowing and encodes that vector. **Stream and write** performs the identical conversion through an exact-length iterator. JSON and Postcard use Serde's `collect_seq`. The three row layouts use `encode_iter`. Columnar needs several passes and has no streaming case.
- **Quantity scan** sums one column. JSON deserializes a projected record containing just that field. Columnar validates the full frame, builds a directory of borrowed slices and iterates the selected column. This comparison includes the different amounts of work the formats require for projection.

**Refresh request** starts with an independent client page of owned records and a sender snapshot. The timer includes creating and dropping a fresh message, validating it and updating the client. JSON and Postcard send the full page and deserialize in place. General uses a full frame and `decode_into`. Delta compares the sender's records first. Known delta receives a complete list of changed positions. The capped strategy starts discovery and calls `Delta::encode_if_sparse` with a budget of one eighth of the page, rounded down. On exceeding that budget the sender stops discovery and sends a full General frame. This fraction is a benchmark setting. The application chooses its own cutoff. Each trial alternates the inputs and checks both directions before timing. One fractional field changes in zero, one or all rows. With one row the last two cases are identical and measured once. A request uses a fresh revision pair and an existing client vector. These comparisons measure a full refresh strategy against an update strategy. They do not compare competing delta formats. A producer must still supply a stable selection, an exact base and an applicable revision.

**Copy controls** start with finished output. `copy_frame` copies an existing General frame into a fresh vector. `clone_rows` clones existing owned records, including their individual strings, then releases them. Its payload size is zero because it never uses a wire format. These controls help identify allocation costs and do not count as codec speedups. Other allocation strategies and machines may give different results.

The test creates and verifies frames before timing. Each process rotates the case order and alternates direction. After six warmups it records 101 samples per case, or 51 for 4,096 rows. A one-row sample contains 96 calls and a 16-row sample contains eight. Larger batches use one call per sample. Outputs pass through `black_box`. Times include the codec work and normal result disposal. Only the two explicit conversion cases include model projection. No database, transport or rendering is timed.

The additional binary control is [Postcard 1.1.3](https://docs.rs/postcard/1.1.3/postcard/). It uses a fresh vector or a reusable slice for writes. Both reading paths check for a trailing remainder. It uses the already agreed Rust types without carrying the CSF1 field descriptors. `postcard_x` compares the Postcard median to the row's median within each process. A value below one means Postcard was faster. The column scan omits that control. For updates, `postcard_x` compares against a complete replacement sent with Postcard. For the copy controls it is diagnostic only.

The summary reports the median of the per-process medians. `p95_ns` is the median of per-process nearest-rank p95s. Ratios divide the JSON statistic by the corresponding binary statistic within each process before combining the ratios. The minimum and count of runs at or above 10× expose variability. All byte counts include headers and descriptors.
