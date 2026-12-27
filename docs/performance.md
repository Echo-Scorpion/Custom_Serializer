# Performance

The target is at least 10× for each operation against a named baseline. Track each size and ownership model separately. Faster serialization alone cannot establish the time to query, transfer and display a page.

## Results on the development laptop

**The across-the-board 10× goal remains open.** On the synthetic 200-row page, General wrote fresh frames **11.17× / 11.26×** as fast as Serde JSON and decoded borrowed rows **13.80× / 13.99×** as fast. Decoding into fresh strings reached 4.16× / 4.07×. Refreshing existing strings reached 11.31× / 11.74×. The two figures in each pair are from the **primary / repeat** studies.

[Primary table](measurements/primary/summary.csv) · [Repeat table](measurements/repeat/summary.csv) · [Primary samples](measurements/primary/samples.csv.gz) · [Repeat samples](measurements/repeat/samples.csv.gz)

### How often did we meet 10×?

Each row counts comparisons against the equivalent JSON operation. The first threshold column counts cases whose typical result cleared 10× in both studies. The next counts those that did so in **every** individual process. The last column applies the same test to the 95th percentile. The count excludes Postcard, the JSON baseline and the two copy controls.

| Comparisons | Total | Both study medians ≥10× | All ten run medians ≥10× | All ten p95s ≥10× |
| --- | ---: | ---: | ---: | ---: |
| 1 row | 56 | 3 | 1 | 0 |
| 16 rows | 56 | 40 | 35 | 23 |
| 200 rows | 56 | 43 | 32 | 16 |
| 4,096 rows | 56 | 39 | 28 | 8 |
| All codec operations | 224 | 125 | 96 | 47 |
| Page updates, separate study group | 66 | 42 | 41 | 37 |

These operations share code, input data and one machine. The counts cannot predict the percentage of real requests that will meet the target. The separate [change-budget sweep](#choosing-a-change-budget) varies the location and number of updates on a single page size. Its results are excluded from these totals.

### General with borrowed strings

These use a fresh output vector in both directions. Small frames pay for their header and 15 field descriptors on each call.

| Rows | General bytes | JSON bytes | Write vs JSON | Read vs JSON |
| --- | ---: | ---: | ---: | ---: |
| 1 | 293 | 234 | 4.25× / 4.31× | 7.12× / 7.15× |
| 16 | 1,894 | 3,918 | 14.70× / 15.04× | 15.82× / 15.22× |
| 200 | 21,363 | 49,681 | 11.17× / 11.26× | 13.80× / 13.99× |
| 4,096 | 433,666 | 1,029,941 | 13.40× / 13.70× | 15.83× / 15.58× |

### All four layouts with borrowed strings at 200 rows

The JSON page is 49,681 bytes. Postcard uses 15,777 bytes. Gains against Postcard are smaller, and values below one favor Postcard. Each reader produces a fresh vector of records with text borrowed from the input.

| Layout | Bytes | Write vs JSON | Read vs JSON | Write vs Postcard | Read vs Postcard |
| --- | ---: | ---: | ---: | ---: | ---: |
| General | 21,363 | 11.17× / 11.26× | 13.80× / 13.99× | 2.11× / 2.09× | 2.03× / 1.97× |
| Fixed | 33,804 | 12.76× / 13.16× | 11.90× / 11.83× | 2.42× / 2.39× | 1.73× / 1.69× |
| Compact | 15,979 | 10.45× / 10.60× | 12.10× / 12.12× | 1.97× / 1.99× | 1.78× / 1.60× |
| Columnar | 21,427 | 10.02× / 10.39× | 10.83× / 11.21× | 1.91× / 1.93× | 1.60× / 1.35× |

### Ownership, conversion and variability at 200 rows

The two time columns show the median elapsed time per page in microseconds. The lowest run is the smallest median gain in either series. The p95 gain compares the respective tail times.

| Operation | Time in µs | JSON in µs | Median gain | Lowest run | p95 gain |
| --- | ---: | ---: | ---: | ---: | ---: |
| General write | 9.70 / 9.70 | 107.20 / 111.20 | 11.17× / 11.26× | 10.94× | 11.06× / 11.88× |
| General read | 12.80 / 14.00 | 179.40 / 195.00 | 13.80× / 13.99× | 12.88× | 12.45× / 12.58× |
| General read into fresh strings | 70.00 / 63.70 | 291.10 / 261.70 | 4.16× / 4.07× | 3.75× | 4.20× / 4.02× |
| General refresh existing strings | 17.40 / 14.40 | 181.40 / 160.90 | 11.31× / 11.74× | 10.43× | 10.59× / 11.87× |
| General read into inline text | 19.30 / 17.90 | 202.40 / 195.60 | 10.85× / 10.88× | 10.02× | 9.68× / 9.61× |
| Fixed read into inline text | 20.30 / 19.70 | 202.40 / 195.60 | 9.87× / 9.93× | 8.20× | 8.59× / 9.39× |
| General convert and write | 15.10 / 14.80 | 141.30 / 151.60 | 9.86× / 10.19× | 9.11× | 9.45× / 9.90× |
| General stream and write | 10.30 / 10.40 | 109.50 / 108.80 | 10.55× / 10.16× | 9.88× | 9.61× / 10.27× |
| Columnar quantity scan | 10.30 / 9.90 | 134.40 / 121.80 | 12.04× / 12.10× | 10.46× | 11.34× / 11.55× |

Cloning 200 prebuilt owned records took **49.30 / 46.40 µs**. Decoding a General frame into fresh owned records took 70.00 / 63.70 µs. Each result creates 800 new strings. Reusing those strings reduced the General refresh to 17.40 / 14.40 µs. For one record, copying an already encoded General frame into a fresh buffer took 0.057 / 0.056 µs, compared with 0.109 / 0.109 µs to encode it and 0.468 / 0.471 µs for JSON.

### Repeated requests for an owned 200-row page

These measurements include the sender and receiver. The JSON control replaces the whole page in place. With one change, the patch is 342 bytes and the full General frame is 21,363 bytes. With all rows changed, the patch grows to 22,199 bytes. Sending a full page also allows the recipient to reuse existing strings.

| Response strategy | No changes, µs | One change, µs | All changed, µs | One change vs JSON | All changed vs JSON |
| --- | ---: | ---: | ---: | ---: | ---: |
| Full JSON | 288.60 / 289.70 | 342.90 / 292.50 | 344.50 / 306.50 | 1.00× / 1.00× | 1.00× / 1.00× |
| Full Postcard | 41.90 / 40.40 | 46.70 / 42.00 | 49.10 / 46.90 | 7.29× / 7.02× | 7.02× / 6.88× |
| Full General | 25.60 / 24.40 | 28.50 / 25.40 | 30.80 / 26.30 | 11.69× / 11.57× | 11.35× / 11.71× |
| Find changes | 3.70 / 3.30 | 5.50 / 4.30 | 99.50 / 85.30 | 62.35× / 69.42× | 3.53× / 3.62× |
| Find changes and reuse storage | 3.30 / 3.20 | 4.70 / 3.50 | 45.20 / 36.50 | 72.96× / 83.57× | 7.99× / 8.36× |
| Known positions | 0.300 / 0.300 | 0.900 / 0.700 | 91.80 / 78.30 | 378.75× / 417.86× | 3.72× / 3.91× |
| Known positions and reuse storage | 0.300 / 0.300 | 0.600 / 0.500 | 38.10 / 31.80 | 599.71× / 597.00× | 9.05× / 9.64× |
| Limit of 25 changes | 4.50 / 3.50 | 6.00 / 4.90 | 31.40 / 26.20 | 61.70× / 59.70× | 10.97× / 11.59× |

A known change list is valuable only if the application already has one. It must be complete and apply to the same selection, revision and access scope. Use a full response after a selection change. When discovering changes, measure the cutoff on representative pages. See the [adoption guide](adoption.md).

### Choosing a change budget

[First sweep](measurements/sweep-primary/summary.csv) · [Repeat sweep](measurements/sweep-repeat/summary.csv) · [First samples](measurements/sweep-primary/samples.csv.gz) · [Repeat samples](measurements/sweep-repeat/samples.csv.gz)

A separate test changes a single numeric field on a 200-row page. Each run measures 59 patterns. Rows change at the start, evenly across the page, or at the end. Empty and completely changed pages appear once. The table shows the time in microseconds for both sender and receiver. The patch size assumes a delta is always sent. The capped strategy sends a full 21,363-byte page once the sender finds a 26th change.

| Changes, placement | Patch bytes | Full General | Find changes | Find and reuse | Cap at 25 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0, spread | 240 | 24.30 / 26.10 | 3.60 / 3.90 | 3.30 / 3.30 | 4.30 / 4.80 |
| 1, spread | 342 | 25.60 / 26.10 | 5.00 / 5.20 | 3.70 / 3.80 | 5.10 / 6.00 |
| 8, spread | 1,119 | 26.00 / 24.70 | 8.10 / 7.70 | 5.20 / 5.20 | 9.60 / 8.50 |
| 16, spread | 1,998 | 25.00 / 25.80 | 11.20 / 11.30 | 6.60 / 6.90 | 12.00 / 13.50 |
| 25, spread | 2,778 | 28.30 / 26.30 | 16.60 / 15.70 | 8.20 / 7.90 | 17.50 / 16.40 |
| 26, first | 3,088 | 27.40 / 29.20 | 17.00 / 18.60 | 8.50 / 10.20 | 29.80 / 34.50 |
| 26, spread | 3,109 | 27.00 / 25.30 | 16.50 / 16.10 | 8.90 / 8.70 | 33.50 / 29.70 |
| 26, last | 3,100 | 24.60 / 32.40 | 16.70 / 17.70 | 8.20 / 10.90 | 29.30 / 36.30 |
| 32, spread | 3,748 | 27.20 / 24.40 | 21.10 / 17.70 | 10.60 / 9.40 | 30.90 / 28.20 |
| 48, spread | 5,508 | 29.70 / 29.60 | 30.00 / 31.10 | 15.40 / 16.10 | 33.40 / 33.60 |
| 64, spread | 7,268 | 25.20 / 28.90 | 31.10 / 33.70 | 15.00 / 16.30 | 27.50 / 28.80 |
| 80, spread | 9,041 | 26.20 / 32.30 | 39.30 / 49.00 | 18.80 / 25.10 | 28.40 / 30.80 |
| 100, spread | 11,449 | 25.80 / 25.70 | 44.80 / 44.50 | 21.10 / 21.60 | 27.50 / 28.40 |
| 150, spread | 16,573 | 25.80 / 24.90 | 64.20 / 61.50 | 29.80 / 28.00 | 27.50 / 27.00 |
| 200, spread | 22,199 | 27.20 / 28.90 | 88.70 / 92.00 | 37.50 / 43.70 | 29.10 / 29.50 |

With change discovery, the median time for a patch beat a full General replacement in **42 of 59** patterns in both studies. With reusable replacement storage this increased to **55 of 59**. At 100 evenly spaced changes, reusing storage still saved time on this machine. At 150, a full replacement was faster. These counts weight every synthetic pattern equally.

The distribution of changes matters. With a cap of 25 the sender can stop early when changes occur near the beginning. Finding the last change near the end can add almost a full scan to the cost of sending a whole page. A smaller message can still cost more CPU time. Choose a budget after measuring the expected update pattern and the cost of transport.

### Scope and repeatability

The [benchmark code](../benchmarks/src/main.rs) used Rust 1.93.0 on Windows x64, an AMD Ryzen 7 7840HS, the workspace release profile with thin LTO and one code generation unit, Serde 1.0.228, serde_json 1.0.149 and Postcard 1.1.3. Each primary or repeat study used five processes and 192,430 timed samples across 436 cases. Each separate sweep used five processes and 238,360 samples across 472 cases. This was a shared laptop with background activity and intermittent memory pressure. Scheduling, allocation and timer resolution affect individual measurements. Production latency, transport, database time and rendering require separate application measurements.

The row writer starts with an estimate of eight bytes per cell for variable-size layouts and delta replacements. It caps the estimate at the frame limit, initializes that space and grows if needed. This can use more temporary storage on narrow records. Reusing replacement rows retains their old allocations. Inlining the comparisons can increase the size of generated code. Measure the final consumer with its own compiler, target and release profile.

## Reproduction

```sh
python tools/bench.py --runs 5 --output target/study
python tools/bench.py --verify target/study
python tools/bench.py --compare docs/measurements/primary docs/measurements/repeat
python tools/bench.py --sweep --runs 5 --output target/update-sweep
python tools/bench.py --compare docs/measurements/sweep-primary docs/measurements/sweep-repeat
```

The Rust dependencies use the workspace lockfile. Add `--offline` once they have been fetched. The default command creates a fresh directory under `target`. It retains compressed raw samples in `samples.csv.gz` and a machine-readable `summary.csv`. Verification recomputes the entire table. The comparison command checks both tables, pairs cases by layout, ownership, operation and size, and counts gains from unrounded ratios. Use `cargo test --locked -p serializer-bench` to check the data and implementations without a release build. Use `--quick` for a short 200-row experiment. It is unsuitable for reporting a speed guarantee.

## Workload

The [benchmark](../benchmarks/src/main.rs) uses a synthetic inventory page of 1, 16, 200 or 4,096 records. Each row has 15 fields, including four bounded strings, UTF-8 text, a nullable quantity, finite fractional values, negative integers, a boolean and a 64-bit revision. The string contents require no JSON escaping, so both readers can borrow directly. These data fit each layout and round-trip exactly through the controls.

- **Write** allocates a new buffer and destroys it after the call. **Reuse** writes to an existing vector. JSON uses `serde_json::to_vec` and `serde_json::to_writer`.
- **Read** creates and drops a fresh vector of complete records. **Refresh** reuses a vector and its fields. Serde uses `Deserialize::deserialize_in_place` with the derive crate's `deserialize_in_place` feature and checks for trailing bytes. All implementations produce the same ownership model.
- **Borrowed** strings refer to the input. **Owned** strings use independent `String` allocations. **Inline** strings have capacities of 16, 48, 16 and 8 UTF-8 bytes. All readers produce the corresponding Rust type.
- **Convert and write** starts from the same storage model with owned strings and scaled integers. It builds a projected vector, checks integer narrowing and encodes that vector. **Stream and write** performs the identical conversion through an exact-length iterator. JSON and Postcard use Serde's `collect_seq`. The three row layouts use `encode_iter`. Columnar needs several passes and has no streaming case.
- **Quantity scan** sums one column. JSON deserializes a projected record containing just that field. Columnar validates the full frame, builds a directory of borrowed slices and iterates the selected column. This comparison includes the different amounts of work the formats require for projection.

**Refresh request** starts with an independent client page of owned records and a sender snapshot. The timer includes creating and dropping a fresh message, validating it and updating the client. JSON and Postcard send the full page and deserialize in place. General uses a full frame and `decode_into`. Delta compares the sender's records first. Known delta receives a complete list of changed positions. The two strategies labeled “reuse storage” use the same wire format and retain the rows displaced by the preceding patch. The preflight and warmup steps populate this per-client buffer before measurement. The fresh variants allocate replacements for each request and release the displaced rows. The capped strategy starts discovery and calls `Delta::encode_if_sparse` with a budget of one eighth of the page, rounded down. On exceeding that budget the sender stops discovery and sends a full General frame. This fraction is a benchmark setting. The application chooses its own cutoff. Each trial alternates the inputs and checks both directions before timing. One fractional field changes in zero, one or all rows. With one row the last two cases are identical and measured once. A request uses a fresh revision pair and an existing client vector. These comparisons measure a full refresh strategy against an update strategy. They do not compare competing delta formats. A producer must still supply a stable selection, an exact base and an applicable revision.

**Copy controls** start with finished output. `copy_frame` copies an existing General frame into a fresh vector. `clone_rows` clones existing owned records, including their individual strings, then releases them. Its payload size is zero because it never uses a wire format. These controls help identify allocation costs and do not count as codec speedups. Other allocation strategies and machines may give different results.

The test creates and verifies frames before timing. Each process rotates the case order and alternates direction. After six warmups it records 101 samples per case, or 51 for 4,096 rows. A one-row sample contains 96 calls and a 16-row sample contains eight. Larger batches use one call per sample. Outputs pass through `black_box`. Times include the codec work and normal result disposal. Only the two explicit conversion cases include model projection. No database, transport or rendering is timed.

The additional binary control is [Postcard 1.1.3](https://docs.rs/postcard/1.1.3/postcard/). It uses a fresh vector or a reusable slice for writes. Both reading paths check for a trailing remainder. It uses the already agreed Rust types without carrying the CSF1 field descriptors. `postcard_x` compares the Postcard median to the row's median within each process. A value below one means Postcard was faster. The column scan omits that control. For updates, `postcard_x` compares against a complete replacement sent with Postcard. For the copy controls it is diagnostic only.

The summary reports the median of the per-process medians. `p95_ns` is the median of per-process nearest-rank p95s. Ratios divide the JSON statistic by the corresponding binary statistic within each process before combining the ratios. The minimum and count of runs at or above 10× expose variability. All byte counts include headers and descriptors.
