# Performance

The target is at least 10× for each operation against a named baseline. Track each size and ownership model separately. Faster serialization alone cannot establish the time to query, transfer and display a page.

## Inspect two studies together

Use a new output file for each report. The following example reads the original Rust study and the independent one-record study included in the source distribution.

```sh
python tools/report.py --pair docs/measurements/primary docs/measurements/repeat --pair docs/measurements/single-primary docs/measurements/single-repeat --output target/compare.html
```

Open the result locally. It works offline. Change the control to Postcard to see where an optimized binary format closes the gap. For validation, compare with the typed General reader. For prepared pages, first compare the same preparation in both formats. Then use **Fresh · same codec** to isolate the gain from preparing in advance. For exclusive edits, use **Immutable · same codec** to see what changing ownership contributed. A control that covers only part of a study narrows the displayed cases to those with a matching baseline. The count describes the visible cases.

In Rust studies with at least two format controls, choose **Fastest format** to compare against the lowest control time in each process. The report selects the fastest of JSON, Postcard and, for quantity scans that include it, streaming JSON. It chooses separately for the median and p95 before combining ratios across processes. The winner can change across runs, so the combined control has no single byte count. Select a named format to inspect its size. Copies, alternate preparation strategies and other diagnostics stay separate.

The Rust **Update** and **Change sweep** panels distinguish three questions. **Full replacement** compares sending a complete page in each format. **Delta against full** compares a patch with JSON and Postcard replacements. **Adaptive fallback** includes discovery before sending a full General page. At 200 rows, the capped sender still sends a delta for 25 changes and falls back on the 26th. These groups preserve every case. The summary CSV and command-line comparison keep their original controls and groupings.

A row clears the target when **both** studies reach 10× for the median and p95 ratios. The two dots show the lower result for each measure separately. A lower result below 1× means the control was faster in at least one study. Expand a row to inspect both measurements, byte counts and how often the gain reached 10× in individual processes. The targets use exact ratios of raw batch durations, with calls per batch accounted for before comparisons. The times shown separately can have different middle processes, so dividing the displayed times can give a different result. The p95 describes the distribution of timed batches within each process.

For index tests, the size selector refers to source rows. A lookup returns one record. Page operations return at most the last 16. The byte count covers the indexed input for a lookup and the emitted frame for a page. Expand a case to check the samples per process. In a quick check with 11 samples the nearest-rank p95 is the maximum, so use full studies for decisions about the target.

Use another `--pair` for each nonoverlapping Rust study. Timings from different releases remain historical evidence. Run both sides on the same machine, compiler and revision to measure a new release. The report rejects mismatched trial counts, different payload sizes, edited summaries, repeated samples and overlapping workload groups. It cannot verify which compiler, machine or binary produced a CSV. The pilot uses a different measurement format and has [its own verifier](pilot.md).

## Reading small batches

The typed readers check the same frame header, schema descriptors and limits on every call. In release builds the header check can use the record's compile-time field count. A Columnar batch keeps up to 16 column cursors in a local array, which occupies 256 bytes on a 64-bit target. Wider batches and retained column views still use a vector. Before converting the first record, the reader checks all directory entries, minimum column lengths and exact lengths for required scalars. Owned fields can still allocate. The row storage and field limits are unchanged.

The two experiments below are summarized here. Their raw samples are outside the seven archived study pairs. Both compared the same readers with the earlier implementation on synthetic records with 15 fields. Each study used ten processes and 31 timed batches per case after six warmups. The batch clock covered 96 calls at one row, eight at 16 rows and one at larger sizes. One-row Columnar batches improved by 1.54× and 1.52× at the median across fresh and reused destinations and three text ownership models. With 500 rows the gains were 1.04× and 1.05×. The improvement shrank as decoding fields accounted for more of the work.

The combined experiment improved paired medians in 29 of 30 Columnar cases across both studies, and improved both the median and p95 in 25. A 4,096-row borrowed refresh measured 1.04× in the first study and 0.98× in the second. Four cases cleared 10× for both measures against JSON and none did so against Postcard. These measurements compare isolated candidate code in the same executable. Code generation and the size of each consumer can change after integration. Inlining may increase executable size, especially for programs with many record types. For release numbers, build each consumer with its normal feature set and run the `--single` and batch studies twice. Compare like ownership, batch size and allocation policy in the [paired report](#inspect-two-studies-together).

For a borrowed Columnar refresh, the same input bytes were used by both implementations. Each pair below gives the first and second study. Latencies are microseconds per call in the combined candidate. Gains are relative to the earlier Columnar implementation.

| Rows | Frame bytes | Median µs | p95 µs | Median gain | p95 gain |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 357 | 0.293 / 0.189 | 0.346 / 0.306 | 1.64× / 1.70× | 1.60× / 1.61× |
| 16 | 1,958 | 2.46 / 1.98 | 3.44 / 2.41 | 1.09× / 1.09× | 1.09× / 1.17× |
| 200 | 21,427 | 33.8 / 25.4 | 49.15 / 38.6 | 1.04× / 1.03× | 0.97× / 1.04× |
| 500 | 53,178 | 91.1 / 66.05 | 116.2 / 97.25 | 1.01× / 1.03× | 1.03× / 1.03× |
| 4,096 | 433,730 | 664.6 / 502.35 | 880.35 / 642.85 | 1.04× / 0.98× | 0.99× / 0.98× |

Forcing the header check into every typed reader had mixed results. On its own, it improved both measures in both studies on 15 of 30 General, 10 of 30 Compact, 11 of 30 Columnar and 8 of 30 Fixed cases. Fresh Fixed reads with inline text lost every paired median at 200 rows (33,804 bytes) in both studies. At 500 rows (84,204 bytes), the ratios were 0.940× / 0.950× at the median and 0.968× / 0.965× at p95. Fixed therefore keeps a separate call to the same check. This experiment isolates the compilation choice, without identifying a specific processor-level cause.

## Checking a Rust refresh

The change sweep measures when sending fewer rows beats sending a full replacement. A stricter test gives every writer the same complete, sorted change list and every receiver the same approval policy. To run that comparison from the source workspace, choose two unused folders and a new report file.

```sh
python tools/bench.py --approval --runs 10 --output target/approval-a
python tools/bench.py --approval --runs 10 --output target/approval-b
python tools/bench.py --compare target/approval-a target/approval-b
python tools/report.py --pair target/approval-a target/approval-b --output target/approval.html
```

The 71 operations cover 1, 16, 200, 500 and 4,096 rows. Each size has one load. The remaining operations change zero, one, up to four, half or all positions, omitting duplicates. The number after a stage counts changes. Every packet carries a stream ID, base and next revision, row count and each changed position and row. A complete initial snapshot needs just one revision.

| Stage | Work inside the timer |
| --- | --- |
| Load | Decode an existing snapshot into owned rows, check live access, checkpoint, ordered keys and all totals, then release the client. |
| Write | Encode the known changes into reusable storage. |
| Scan | Write, read, check the proposed changes against the previous page, recompute all eight totals, approve and commit. |
| Adjust | Do the same work using the prior approved totals and the old and new values at each changed position. |

Select **JSON** and **Postcard** for comparisons within the same stage. **Full scan · same codec** compares the two policies for General. A gain there measures work saved by the application. Both policies use the same batch size at each change count. With more than one row, each sample times 96 calls for zero or one change and 24 calls for four changes. The other samples follow the workspace rule of 96 calls at one row, eight at 16 and one at larger sizes. The p95 describes a batch average. The command-line comparison counts gains over JSON.

The fixture alternates two sets of stock values. Every revision advances by one, even if nothing changes. Keys include non-ASCII text. Counts cover active rows, absent count dates, missing notes and null notes. The other totals sum on-hand, allocated, incoming and integer monetary values using 128-bit accumulators. A present note may contain zero. Both Serde controls use positional fields and an explicit tag for the three note states. This Rust-to-Rust JSON carries exact unsigned integers above the safe range for JavaScript numbers.

The sender already has the edits. Each receiver has its own trusted approval for a stream, revision, actor, role, generation, business date and totals. It checks the live context at acceptance. Load establishes the key order and changes must keep the key at each position. All routes bound a packet to 512 KiB and a page to 4,096 rows. Before timing, the harness independently discovers changes from the two pages, compares the exact bytes with the allocating writers and checks complete rows in both directions. After timing, the harness checks the final packet and any committed state. Totals alone cannot detect every substitution of equal value.

Obtaining access and computing the expected totals happen in advance. Scan and Adjust assemble the grant and pass it to the receiver inside the clock. The timed paths exclude discovering changes, building the initial packet, transport, compression and rendering. Staging capacity and output buffers are reused after warmup. Use the [client study](pilot.md) for cross-runtime checks and end-to-end costs.

## Writing from rows and columns

Run the column study twice on an otherwise idle machine. Keep both raw directories.

```sh
python tools/bench.py --columns --runs 10 --output target/columns-a
python tools/bench.py --columns --runs 10 --output target/columns-b
python tools/bench.py --compare target/columns-a target/columns-b
python tools/report.py --pair target/columns-a target/columns-b --output target/columns.html
```

The three synthetic sources cover a short text key, a stock row with two strings, a fractional quantity, a nullable bin and a boolean, and six integer ledger fields. Each has 1, 16, 200, 500 and 4,096 records. The following groups answer different questions.

| Source | Paths | Costs inside each call |
| --- | --- | --- |
| `rows` | `general`, `columnar` | Encode directly from typed records |
| `rows` | `staged`, `staged_reuse` | Gather all fields and presence tags, then write Columnar. The second path retains the staging vectors' capacity |
| `ready` | `typed`, `template` | Bind existing dense slices to field IDs and write Columnar under a derived or previously compiled schema |

Outputs use reusable buffers. JSON writes through Serde to a vector. Postcard writes into an exactly sized slice. Both serialize records for `rows` and the same named arrays and tags for `ready`. In each group the reader checks the controls against the full original input before timing. Each Columnar candidate must reproduce the complete frame of the ordinary row writer, including the directory and all descriptors.

The default targets use each group's own controls. The extra **Columnar from rows** comparison shows the effect of changing the input representation. Only the `rows` group charges transposition. Use `staged_reuse` to see whether avoiding repeated allocations recovers that cost. The `row_writer_x` and `row_writer_p95_x` columns in the summary record paired ratios against the original Columnar row writer. Charge conversion from other languages separately.

## Sending a prepared page over TCP

Run `python tools/bench.py --transport --runs 10 --output target/transport-a`, repeat with a new directory and pass both directories to `tools/report.py --pair`. The sender and receiver use IPv4 loopback with Nagle's algorithm disabled. Each format has a persistent connection. Every timed call ends after the receiver checks the exact bytes against the ordinary encoder and replies with one acknowledgment byte. The byte column includes this reply. No connection setup, network headers, application request, parsing or rendering is charged.

The receiver already knows the expected page, including its length. This is a benchmark of delivery to a byte-checking sink. Applications still need their own framing, authorization and receiver checks. The source has twice as many records as the output. The selection is a contiguous range, scattered positions or the first eight positions repeated in order. The one-record case has no repetition.

| Stage | Work in the timed request |
| --- | --- |
| Capture | Prepare the entire source, select and send |
| Send | Select from a prepared source and send |
| Fresh | Serialize the requested records already in order and send |
| Packet | Send a complete, previously assembled response |

All four formats have an ordinary send path that reuses a contiguous buffer. JSON and Postcard also have prepared row offsets. The General and Compact variants ending in `_vectored` use [`write_to`](api.md) to send at most 16 slices at a time. Choose **Contiguous · same codec** to isolate the effect of changing the write strategy. A long list of unrelated rows can require many writes. A single copy can be faster there. **Packet · same codec** isolates how much time is spent beyond sending the same prebuilt bytes. Packet reuse only applies when both the revision and the authorized selection still match.

## General writer storage

In 0.3 the General writer sizes a fixed set of required scalars exactly. For variable text or bytes it starts with a four-byte length and up to 12 bytes of expected content. The estimate includes presence tags. For at least 64 records where the typical width is at least three times the minimum, it estimates the rest from the first 32 records already written. The same sizing rule applies to General replacements in deltas. There is no extra pass over the input or extra call to an adapter.

A short or unusually sparse prefix can still trigger a resize. A long prefix can leave unused capacity. The estimate and each growth step respect the frame limit. The limit does not cap allocator overhead or the capacity a caller already retained. General can reuse initialized bytes on the next complete overwrite. Clearing a buffer on failure discards its length and preserves its allocation.

For small records with only required built-in scalar fields, the derive macro can write a whole slice into initialized General or Fixed storage. This trades generated code size for fewer per-field checks. Short destinations use the ordinary field order, including the first failing value. Nonfinite numbers remain invalid. The optimization adds no platform-specific code or runtime dependency. Compare the final application binary with its deployment profile and include single-record cases.

## Checking a complete frame

Run `python tools/bench.py --validation --runs 10 --output target/validation-a` twice with distinct output directories. Compare them with `python tools/bench.py --compare target/validation-a target/validation-b`. This measures a count after consuming an entire valid message, including its length checks. It excludes network transport, identity verification, record retention and authorization. The mixed case uses the standard 15 fields. The other three cases isolate required integers, finite doubles and boolean flags.

| Reader | What the timed call does |
| --- | --- |
| `json` and `postcard` | Visit the typed sequence and check the remainder without building a vector. Mixed text borrows the input. |
| `general` | Walk the typed General reader, discarding each row. |
| `dynamic` | Run the template callback once per row with a reusable array of cells. |
| `check` | Validate the complete General frame against a previously checked template. |
| `offsets` | Also fill a reusable offset vector for later selections. |
| `compile` | Compile the trusted empty frame inside each timed call, then validate. |

The controls use their native rules on the same valid records. They do not carry the General descriptors or impose every adapter and width rule. For an all-integer record with no presence tags, the header and body length prove wire validity. No array scan is necessary. An offsets request still records every boundary. Floats, booleans, tags and text require inspecting the values. This distinction matters when interpreting ratios. `typed_x` and `typed_p95_x` compare with the typed General reader. `speedup` compares with JSON and `postcard_x` compares with Postcard. A factor above one favors the measured reader.

## Measuring exclusive updates

Use `python tools/bench.py --exclusive --runs 10 --output target/edits` and verify with `python tools/bench.py --verify target/edits`. Repeat with a new directory and use `--compare` on both. The benchmark alternates two revisions and checks all bytes in both directions against ordinary encoding. JSON and Postcard keep their own encoded rows and offsets and can also overwrite equal-width rows. The operation excludes discovery of changed positions, transfer and rendering.

| Preparation charged | Immutable version | Exclusive version |
|---|---|---|
| Encode the changed records each call | `copy` | `mutate` |
| Apply an existing encoded patch | `staged` | `apply` |

In `same`, every changed row keeps its length. In `shift`, lengths change in pairs while the total stays constant. The exclusive controls exploit this pairing and move the intervening bytes in place. The library checks arbitrary changes. The byte count is the size of the final encoded batch. `speedup` and `postcard_x` compare matching ownership and preparation. `copy_x` compares with the immutable operation in the same format. Read these separately to identify gains from exclusive ownership.

## Prepared selections and replacements in 0.3

Prepare a batch when several requests can reuse it. In two separate studies a shuffled 200-row General selection took **2.55 / 2.70 µs**. It was 43.14 / 43.07× as fast as writing fresh JSON. Against an equally prepared JSON producer it ran at **0.98 / 0.96×**. Reuse accounts for most of the first comparison. A caller serving one small page still has to pay the initial capture cost.

Each pair below shows primary / repeat on Windows x64, Rust 1.93.0, release profile, commit [0d88aa1](https://github.com/Echo-Scorpion/Custom_Serializer/commit/0d88aa10b7b1cae4ec24d76efe93a7e2ffab104e). Time includes the checked selection into an existing buffer or the construction of an immutable replacement, including encoding its patch. The three ratio columns are paired medians. Larger than one favors this library. The last column measures the gain over encoding the same values from scratch in the same format.

| Codec | 200 rows | Median µs | p95 µs | vs prepared JSON | vs prepared Postcard | vs fresh |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| General | Sorted | 1.20 / 1.20 | 1.50 / 1.50 | 1.29 / 1.33 | 0.57 / 0.55 | 9.50 / 8.64 |
| General | Shuffled | 2.55 / 2.70 | 3.25 / 3.30 | 0.98 / 0.96 | 0.77 / 0.75 | 3.91 / 3.90 |
| General | Repeats | 2.75 / 2.75 | 3.30 / 3.30 | 0.98 / 0.96 | 0.77 / 0.78 | 3.81 / 3.91 |
| General | Replace 2 | 2.60 / 2.45 | 14.40 / 13.40 | 10.25 / 9.87 | 0.83 / 0.79 | 5.38 / 6.03 |
| General | Replace 20 | 3.80 / 3.90 | 15.50 / 15.90 | 8.29 / 7.88 | 1.17 / 1.13 | 3.58 / 3.87 |
| General | Replace 200 | 22.00 / 21.25 | 45.70 / 44.80 | 7.50 / 7.48 | 1.53 / 1.55 | 0.60 / 0.57 |
| Compact | Sorted | 1.05 / 1.00 | 1.35 / 1.30 | 1.48 / 1.50 | 0.62 / 0.62 | 11.47 / 10.25 |
| Compact | Shuffled | 2.50 / 2.55 | 3.20 / 3.25 | 1.02 / 1.02 | 0.79 / 0.79 | 3.85 / 4.00 |
| Compact | Repeats | 2.60 / 2.65 | 3.30 / 3.20 | 1.00 / 1.02 | 0.79 / 0.80 | 4.26 / 4.18 |
| Compact | Replace 2 | 1.85 / 1.65 | 3.10 / 2.70 | 12.66 / 13.73 | 1.02 / 1.09 | 8.82 / 10.36 |
| Compact | Replace 20 | 3.45 / 3.05 | 5.80 / 5.55 | 9.01 / 9.10 | 1.28 / 1.29 | 4.21 / 5.03 |
| Compact | Replace 200 | 22.70 / 22.60 | 39.00 / 39.50 | 7.39 / 7.64 | 1.49 / 1.49 | 0.72 / 0.70 |

**10× coverage.** Across General and Compact, 13 of 24 fresh writes, 1 of 8 captures, 0 of 24 prepared selections, 8 of 20 complete rebuilds and 1 of 20 immutable replacements reached the target in both studies against the corresponding JSON operation. The qualifying replacement was Compact with two changes among 200 rows. No case reached 10× over the corresponding Postcard operation in both studies. Against *fresh* JSON, 18 of 24 prepared selections and 12 of 20 replacements reached 10× twice. The one-record rows repeat the same trivial order in three timing groups. They carry a full schema header, so using a batch to serve a lone record is costly.

For the 200-row sorted and shuffled frames, General wrote 21,363 bytes, Compact 15,979, Postcard 15,777 and JSON 49,681. Each binary capture also holds 800 bytes of offsets in memory. An immutable replacement leaves the old batch available and allocates a complete new batch. Rebuild directly when every row changed. A known sparse wire delta is a separate operation that requires a matching receiver checkpoint.

The [benchmark](../benchmarks/src/pages.rs) uses the same projected 15-field records for all writers. Each prepared control stores contiguous row bytes with four-byte offsets and coalesces contiguous runs. The Postcard control uses the vector length prefix and JSON adds array delimiters. These synthetic controls receive valid indices. Production writers also check positions and resource limits. All four outputs must match their ordinary writer exactly before timing. Setup, preselected fresh writes, prepared copies, rebuilds and replacements run separately. There is no query, network or rendering in this table.

Each [primary](measurements/pages-primary/summary.csv) and [repeat](measurements/pages-repeat/summary.csv) study ran ten fresh processes. Within each operation the order rotates and reverses, with six warmups and 101 measured samples per process (51 at 4,096 rows). A one-record sample averages 96 calls. Other samples cover a single call. The table reports the median of process medians and of nearest-rank process p95s. Interference from other laptop work is visible in replacement tails. See [verification](verification.md#prepared-pages) to reproduce the runs and check the raw archives.

## Current Rust index and projection controls

The [index study](../benchmarks/src/index.rs) compares General and Compact with JSON and Postcard on 1, 16, 200, 500 and 4,096 records. Each index gets the source count. Postcard checks the serialized count, parses every borrowed row to find its end, then checks for trailing data. Lookups use the same rotating positions for every format. A copied Postcard page gets its own count prefix, so it can go to a receiver with no source index. Each page is checked against fresh serialization. The study reports input bytes for reads and output bytes for pages.

A Postcard index keeps the whole input alive, plus four bytes per record for its end offset and four bytes for the first record's start. This excludes container metadata and spare capacity. Lookup and copy reuse the index. Reserialization starts with materialized rows. A copied page owns its bytes, so the original input can be released once all borrows end.

The [quantity study](../benchmarks/src/main.rs) reads a complete batch each time. The original JSON projection keeps one integer per record. Streaming JSON sums the same field without allocating that vector. Postcard walks typed records and checks the end of the sequence. Columnar validates the full frame before reading the selected field. These controls cover valid inputs. JSON can skip unselected fields, so a matching sum alone cannot establish equivalent validation of malformed data.

Use two fresh directories with the same revision and options for each comparison. The CSV keeps the original JSON reference. The offline report also offers the other controls for each operation.

```sh
python tools/bench.py --index --runs 10 --output target/index-a
python tools/bench.py --index --runs 10 --output target/index-b
python tools/bench.py --runs 10 --output target/batch-a
python tools/bench.py --runs 10 --output target/batch-b
python tools/report.py --pair target/index-a target/index-b --pair target/batch-a target/batch-b --output target/reads.html
```

The historical tables below retain their original work and controls. The verifier can replay those complete archives, and the report refuses to pair different case sets.

## Repeated Rust lookups in 0.2

In 20 fresh processes on the development laptop, an indexed General lookup in a 200-row frame took about **76–78 ns** per record, compared with **777–811 ns** for similarly indexed JSON. A fully decoded vector returned a borrowed copy in **15–16 ns**. Choose a vector when that extra memory is worthwhile. The new index stores 800 bytes of offsets for this frame, compared with 27,200 bytes of borrowed records in the vector. Both keep the source frame alive. These are logical storage sizes on this 64-bit build, excluding container headers and allocator capacity.

| Source rows | General lookup vs indexed JSON | Compact lookup vs indexed JSON |
| ---: | ---: | ---: |
| 1 | 13.81× / 13.85× | 11.62× / 11.57× |
| 16 | 12.74× / 12.79× | 11.04× / 10.57× |
| 200 | 10.74× / 10.85× | 8.85× / 9.09× |
| 4,096 | 6.93× / 6.73× | 5.27× / 4.99× |

The ratios are medians of paired process ratios in the primary and repeat studies. The cost of building a 200-row General index was **12.35 / 12.15 µs**, compared with **10.70 / 10.70 µs** for an ordinary General vector. Retaining an index mainly saves space. A single lookup still pays for an initial scan unless a validated index already exists.

The [index benchmark](../benchmarks/src/index.rs) times six operations. It builds an index, decodes a vector, scans through the last record, looks up rotating positions, copies the last 16 rows or fewer into a standalone frame, and separately serializes the same page from records. The JSON control uses the same borrowed type, a real Serde parser and four-byte offsets. It gets the row count for reservation and assumes the fixture's compact JSON array. Both copies use the contiguous bytes between row boundaries and a reusable buffer. On a 200-row source the General copy was **1.50× / 1.50×** as fast as the JSON copy. Both avoided per-cell work.

Each study has ten processes and 67,260 measured samples. The short lookup, copy and page write cases batch 96 calls per sample at every size. The lookup counter starts at zero and advances by 37 modulo the count before each read, including the first. The decoded-vector control reports the memory occupied by records in its bytes column and is excluded from serializer totals. Across both studies, 24 of the 48 binary cases met 10× by paired median. Seventeen did so in every process and nine did so by p95 in every process.

[Primary table](measurements/index-primary/summary.csv) · [Repeat table](measurements/index-repeat/summary.csv) · [Primary samples](measurements/index-primary/samples.csv.gz) · [Repeat samples](measurements/index-repeat/samples.csv.gz)

Use `python tools/bench.py --compare docs/measurements/index-primary docs/measurements/index-repeat` to check these archived results.

The [inventory pilot](pilot.md) measures Python, Rust relay and JavaScript costs separately from these Rust-only results. The [batching study](batching.md) measures the same selection under different request sizes and separates the first usable rows from complete page time.

## Original 0.1 studies on the development laptop

**The across-the-board 10× goal remains open.** On the synthetic 200-row page, General wrote fresh frames **10.68× / 10.61×** as fast as Serde JSON and decoded borrowed rows **12.95× / 13.17×** as fast. Decoding into fresh strings reached 4.23× / 4.24×. Refreshing existing strings reached 11.76× / 11.44×. The two figures in each pair are from the **primary / repeat** studies.

[Primary table](measurements/primary/summary.csv) · [Repeat table](measurements/repeat/summary.csv) · [Primary samples](measurements/primary/samples.csv.gz) · [Repeat samples](measurements/repeat/samples.csv.gz)

### How often did we meet 10×?

Each row counts comparisons against JSON. Codec cases use the equivalent JSON operation. Update cases compare sending and applying changes with refreshing the entire page. The first threshold column counts cases whose typical result cleared 10× in both studies. The next counts those that did so in **every** individual process. The last column applies the same test to the 95th percentile. The count excludes Postcard, the JSON baseline and the two copy controls.

| Comparisons | Total | Both study medians ≥10× | All ten run medians ≥10× | All ten p95s ≥10× |
| --- | ---: | ---: | ---: | ---: |
| 1 row | 56 | 1 | 1 | 1 |
| 16 rows | 56 | 33 | 25 | 19 |
| 200 rows | 56 | 29 | 23 | 18 |
| 4,096 rows | 56 | 34 | 24 | 10 |
| All codec operations | 224 | 97 | 73 | 48 |
| Page updates, separate study group | 66 | 42 | 40 | 34 |

These operations share code, input data and one machine. The [single-record study](#when-the-response-must-contain-exactly-one-record) and the [change-budget sweep](#choosing-a-change-budget) appear separately and are excluded from these totals. The counts cannot predict the percentage of real requests that will meet the target.

### What do specialized layouts add?

Each size has 14 tasks that General can perform. Twelve combine three ownership models with writing, writing into a reusable buffer, reading and refreshing. Two more include conversion. The column scan, single-record study and updates are separate. A task counts once, regardless of how many layouts meet the target.

For each task, choose the layout with the highest unrounded median gain over JSON in the primary study. Break exact ties in order of General, Fixed, Compact and Columnar. Columnar cannot stream the conversion. Keep that choice for the repeat study. Every count below requires at least 10× against the equivalent JSON operation in both studies. The last column shows the best possible coverage with hindsight, using one layout per task.

| Rows | Tasks | General alone | Chosen on first study | Any one layout |
| --- | ---: | ---: | ---: | ---: |
| 1 | 14 | 1 | 1 | 1 |
| 16 | 14 | 10 | 11 | 11 |
| 200 | 14 | 10 | 11 | 11 |
| 4,096 | 14 | 11 | 11 | 11 |
| All sizes | 56 | 32 | 34 | 34 |

The primary study selected Fixed for 31 tasks, General for 24 and Compact for one. General alone covered 32 tasks. Fixed added two more by converting and writing 16 and 200 records directly from an iterator. All 32 tasks that reached 10× with General still reached it with the chosen layout. On the repeat alone, 36 choices reached 10× compared with 34 for General. This is a check on the same inputs and laptop. It cannot predict a new schema or client. The selection considers CPU time only. A payload limit, indexed lookup or column scan can justify a different choice.

### General with borrowed strings

These use a fresh output vector in both directions. Small frames pay for their header and 15 field descriptors on each call.

| Rows | General bytes | JSON bytes | Write vs JSON | Read vs JSON |
| --- | ---: | ---: | ---: | ---: |
| 1 | 293 | 234 | 4.05× / 4.06× | 6.29× / 6.29× |
| 16 | 1,894 | 3,918 | 12.33× / 12.31× | 13.68× / 13.37× |
| 200 | 21,363 | 49,681 | 10.68× / 10.61× | 12.95× / 13.17× |
| 4,096 | 433,666 | 1,029,941 | 12.37× / 12.37× | 13.72× / 14.20× |

### All four layouts with borrowed strings at 200 rows

The JSON page is 49,681 bytes. Postcard uses 15,777 bytes. Gains against Postcard are smaller, and values below one favor Postcard. Each reader produces a fresh vector of records with text borrowed from the input.

| Layout | Bytes | Write vs JSON | Read vs JSON | Write vs Postcard | Read vs Postcard |
| --- | ---: | ---: | ---: | ---: | ---: |
| General | 21,363 | 10.68× / 10.61× | 12.95× / 13.17× | 1.86× / 1.99× | 1.63× / 1.64× |
| Fixed | 33,804 | 12.54× / 12.31× | 9.89× / 10.06× | 2.18× / 2.30× | 1.24× / 1.23× |
| Compact | 15,979 | 9.98× / 9.71× | 10.65× / 11.18× | 1.73× / 1.83× | 1.37× / 1.35× |
| Columnar | 21,427 | 9.88× / 9.65× | 9.78× / 10.05× | 1.73× / 1.79× | 1.28× / 1.24× |

### How does this compare with another binary format?

In the original studies, 220 of 224 batch comparisons had a Postcard baseline. Those four quantity scans used only JSON as a control. Across both studies, Custom Serializer won 189 of those 220 comparisons on median elapsed time and Postcard won 23. The other eight had a tie or a different winner on the repeat. **None reached 10× against Postcard in both studies.** Ranking each comparison by the lower of its two gains, the best result came from writing 16 inline records with Fixed at 4.48× / 4.67×. Postcard uses a schema known to both peers and omits the field descriptors.

The difference also depends on the operation. For fresh writes all 48 comparisons favored Custom Serializer in both studies. For fresh reads 36 of 48 did. A client that already uses a binary format should measure that path directly.

### Ownership, conversion and variability at 200 rows

The two time columns show the median elapsed time per page in microseconds. The lowest run is the smallest median gain in either series. The p95 gain compares the respective tail times.

| Operation | Time in µs | JSON in µs | Median gain | Lowest run | p95 gain |
| --- | ---: | ---: | ---: | ---: | ---: |
| General write | 14.10 / 14.00 | 149.70 / 146.50 | 10.68× / 10.61× | 10.34× | 10.97× / 9.34× |
| General read | 19.90 / 19.80 | 272.00 / 255.50 | 12.95× / 13.17× | 12.60× | 12.53× / 13.23× |
| General read into fresh strings | 93.00 / 95.10 | 393.40 / 400.00 | 4.23× / 4.24× | 3.88× | 4.11× / 4.15× |
| General refresh existing strings | 22.80 / 22.10 | 269.20 / 261.90 | 11.76× / 11.44× | 10.79× | 11.26× / 10.71× |
| General read into inline text | 30.40 / 28.40 | 295.30 / 279.40 | 9.67× / 9.87× | 9.47× | 9.96× / 9.53× |
| Fixed read into inline text | 35.40 / 34.40 | 295.30 / 279.40 | 8.31× / 8.12× | 7.97× | 8.03× / 8.59× |
| General convert and write | 16.40 / 16.80 | 157.90 / 173.70 | 9.40× / 10.34× | 8.79× | 9.25× / 7.08× |
| General stream and write | 15.60 / 15.50 | 147.30 / 149.10 | 9.68× / 9.66× | 8.84× | 9.90× / 10.20× |
| Columnar quantity scan | 18.50 / 18.00 | 200.90 / 184.10 | 10.53× / 10.55× | 9.97× | 11.15× / 11.62× |

Cloning 200 prebuilt owned records took **74.80 / 76.40 µs**. Decoding a General frame into fresh owned records took 93.00 / 95.10 µs. Each result creates 800 new strings. Based on the displayed JSON medians, the time budget for a 10× gain over the fresh JSON read was 39.34 / 40.00 µs per page. The clone control alone exceeded this budget. It illustrates the cost of this ownership choice on this machine, without establishing a theoretical limit. Reusing those strings reduced the General refresh to 22.80 / 22.10 µs. For one record, copying an already encoded General frame into a fresh buffer took 0.091 / 0.102 µs, compared with 0.181 / 0.194 µs to encode it and 0.745 / 0.796 µs for JSON.

### When the response must contain exactly one record

[First study](measurements/single-primary/summary.csv) · [Repeat study](measurements/single-repeat/summary.csv) · [First samples](measurements/single-primary/samples.csv.gz) · [Repeat samples](measurements/single-repeat/samples.csv.gz)

A caller expecting exactly one record can use `decode_one`. On the first borrowed General record, this took **112.50 / 113.54 ns**. Decoding a fresh vector, checking its length and removing the record took **210.42 / 204.17 ns**. Reading a JSON array directly into a one-element array took **1159.38 / 1268.75 ns**.

The table gives the range across three different records and two study medians per record. The first four comparisons use the corresponding direct readers. The last column divides the time for a fresh one-element vector by the direct time for the same binary layout. Each reader produces the same single record.

| Layout | Borrowed vs JSON | Inline vs JSON | Owned vs JSON | Borrowed vs Postcard | Borrowed vs vector |
| --- | ---: | ---: | ---: | ---: | ---: |
| General | 9.73×–11.17× | 7.97×–8.79× | 3.89×–4.09× | 1.18×–1.24× | 1.80×–2.01× |
| Fixed | 7.47×–8.29× | 6.57×–7.29× | 3.60×–3.82× | 0.87×–0.97× | 1.60×–1.86× |
| Compact | 8.46×–9.59× | 7.34×–7.73× | 3.67×–3.87× | 1.03×–1.09× | 1.70×–1.86× |
| Columnar | 8.18×–9.47× | 6.81×–7.50× | 3.62×–3.78× | 1.02×–1.06× | 3.02×–3.41× |

Direct binary readers achieved 10× against direct JSON in **1 of 36** paired cases. None met the goal in all ten process medians. One met it in all ten p95s. For extraction from a vector, none of the 36 paired comparisons reached 10× against vector-based JSON. The direct reader beat vector extraction for **12 of 12** borrowed cases in both studies. The Columnar direct reader checks adjacent offsets and the exact size of each cell without a vector of column cursors. Direct reads still allocate each nonempty owned string. The main batch table above retains its original vector result requirement.

The [single-record workload](../benchmarks/src/single.rs) uses records 0, 1 and 191 from the same synthetic page, each encoded in a one-element sequence. These cover a null order quantity, a Unicode label and a larger numeric example. The direct JSON reader requests a Rust array of length one. Postcard checks its sequence length, reads one record and rejects trailing bytes. Each binary layout checks the complete one-record frame. All vector readers verify the count before extracting the record. Each study uses five processes, 54,540 timed samples across 108 cases and 96 calls per sample. Consecutive processes alternate which mode runs first.

### Repeated requests for an owned 200-row page

These measurements include the sender and receiver. The JSON control replaces the whole page in place. With one change, the patch is 342 bytes and the full General frame is 21,363 bytes. With all rows changed, the patch grows to 22,199 bytes. Sending a full page also allows the recipient to reuse existing strings.

| Response strategy | No changes, µs | One change, µs | All changed, µs | One change vs JSON | All changed vs JSON |
| --- | ---: | ---: | ---: | ---: | ---: |
| Full JSON | 427.90 / 418.70 | 407.10 / 420.40 | 418.10 / 431.50 | 1.00× / 1.00× | 1.00× / 1.00× |
| Full Postcard | 55.50 / 55.30 | 54.00 / 54.90 | 56.20 / 55.90 | 7.54× / 7.49× | 7.16× / 7.76× |
| Full General | 37.30 / 36.70 | 36.40 / 36.60 | 35.90 / 36.10 | 11.18× / 11.33× | 11.18× / 11.90× |
| Find changes | 6.20 / 5.80 | 7.10 / 7.10 | 116.40 / 122.60 | 58.98× / 60.03× | 3.46× / 3.49× |
| Find changes and reuse storage | 5.80 / 5.20 | 6.30 / 6.10 | 51.20 / 51.70 | 66.26× / 67.54× | 7.86× / 8.27× |
| Known positions | 0.400 / 0.400 | 1.10 / 1.10 | 109.00 / 115.50 | 370.09× / 383.45× | 3.78× / 3.74× |
| Known positions and reuse storage | 0.400 / 0.400 | 0.700 / 0.700 | 43.70 / 44.00 | 581.57× / 600.57× | 9.21× / 9.65× |
| Limit of 25 changes | 6.20 / 6.20 | 7.10 / 7.20 | 37.60 / 37.60 | 57.34× / 60.03× | 10.92× / 11.24× |

A known change list is valuable only if the application already has one. It must be complete and apply to the same selection, revision and access scope. Use a full response after a selection change. When discovering changes, measure the cutoff on representative pages. See the [adoption guide](adoption.md).

### Choosing a change budget

[First sweep](measurements/sweep-primary/summary.csv) · [Repeat sweep](measurements/sweep-repeat/summary.csv) · [First samples](measurements/sweep-primary/samples.csv.gz) · [Repeat samples](measurements/sweep-repeat/samples.csv.gz)

A separate test changes a single numeric field on a 200-row page. Each run measures 59 patterns. Rows change at the start, evenly across the page, or at the end. The unchanged and completely changed cases appear once each. The table shows the time in microseconds for both sender and receiver. The patch size assumes a delta is always sent. The capped strategy sends a full 21,363-byte page once the sender finds a 26th change.

| Changes, placement | Patch bytes | Full General | Find changes | Find and reuse | Cap at 25 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0, spread | 240 | 36.70 / 37.70 | 5.80 / 6.40 | 5.60 / 5.80 | 6.00 / 6.40 |
| 1, spread | 342 | 37.10 / 37.60 | 7.00 / 7.30 | 6.00 / 6.10 | 6.90 / 7.10 |
| 8, spread | 1,119 | 36.60 / 36.30 | 12.00 / 12.00 | 8.40 / 8.80 | 11.90 / 12.10 |
| 16, spread | 1,998 | 37.30 / 36.90 | 16.70 / 16.10 | 10.70 / 10.90 | 16.90 / 16.40 |
| 25, spread | 2,778 | 36.50 / 37.40 | 20.80 / 22.50 | 12.00 / 12.70 | 21.10 / 22.20 |
| 26, first | 3,088 | 35.90 / 36.30 | 23.00 / 23.30 | 12.60 / 12.90 | 37.60 / 37.90 |
| 26, spread | 3,109 | 36.60 / 36.40 | 22.60 / 23.60 | 13.60 / 13.10 | 42.50 / 42.50 |
| 26, last | 3,100 | 35.60 / 35.80 | 22.30 / 22.80 | 12.20 / 12.80 | 41.90 / 42.40 |
| 32, spread | 3,748 | 35.90 / 36.30 | 26.60 / 27.60 | 14.50 / 15.30 | 41.10 / 42.00 |
| 48, spread | 5,508 | 35.90 / 36.70 | 36.20 / 36.80 | 18.40 / 19.60 | 39.30 / 40.50 |
| 64, spread | 7,268 | 36.10 / 36.30 | 44.00 / 43.10 | 21.10 / 21.70 | 38.90 / 39.70 |
| 80, spread | 9,041 | 35.70 / 37.20 | 54.30 / 55.70 | 25.40 / 26.60 | 38.70 / 39.90 |
| 100, spread | 11,449 | 36.30 / 36.40 | 65.50 / 67.00 | 30.00 / 30.90 | 39.00 / 39.10 |
| 150, spread | 16,573 | 36.20 / 37.40 | 91.90 / 94.10 | 40.80 / 42.00 | 38.40 / 39.70 |
| 200, spread | 22,199 | 36.70 / 37.30 | 118.50 / 125.30 | 52.10 / 52.10 | 37.60 / 39.00 |

A patch including change discovery beat a full General replacement on both study medians for **41 of 59** patterns. Reusing replacement storage raised this to **55 of 59**. Given a complete list of changed positions, the corresponding counts were **46** and **58**. The strategy capped at 25 changes beat sending a full frame immediately in **25 of 59** patterns. These counts weight every synthetic pattern equally. The distribution of changes matters. With a cap of 25 the sender can stop early when changes occur near the beginning. Finding the last change near the end can add almost a full scan to the cost of sending a whole page. A smaller message can still cost more CPU time. Choose a budget after measuring the expected update pattern and the cost of transport.

### Scope and repeatability

The [batch executable](../benchmarks/src/main.rs) and [single-record executable](../benchmarks/src/single.rs) use [the same records and timing loop](../benchmarks/src/shared.rs). These studies used Rust 1.93.0 on Windows x64, an AMD Ryzen 7 7840HS, the workspace release profile with thin LTO and one code generation unit, Serde 1.0.228, serde_json 1.0.149 and Postcard 1.1.3. Each primary or repeat study used five processes and 192,430 timed samples across 436 cases. Each separate sweep used five processes and 238,360 samples across 472 cases. This was a shared laptop with background activity and intermittent memory pressure. Scheduling, allocation and timer resolution affect individual measurements. Production latency, transport, database time and rendering require separate application measurements.

The original 0.1 studies used an estimate of eight bytes per cell for variable-size layouts and delta replacements. That writer capped the estimate at the frame limit, initialized that space and grew as needed. It could use more temporary storage on narrow records. See [General writer storage](#general-writer-storage) for the current behavior. Reusing replacement rows retains their old allocations. Inlining the comparisons can increase the size of generated code. Measure the final consumer with its own compiler, target and release profile.

## Reproduction

```sh
python tools/bench.py --runs 5 --output target/study
python tools/bench.py --verify target/study
python tools/bench.py --compare docs/measurements/primary docs/measurements/repeat
python tools/bench.py --single --runs 5 --output target/single
python tools/bench.py --compare docs/measurements/single-primary docs/measurements/single-repeat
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
- **Quantity scan** sums one column. See the [current controls](#current-rust-index-and-projection-controls) for the difference between the original projection and the streaming readers.

**Refresh request** starts with an independent client page of owned records and a sender snapshot. The timer includes creating and dropping a fresh message, validating it and updating the client. JSON and Postcard send the full page and deserialize in place. General uses a full frame and `decode_into`. Delta compares the sender's records first. Known delta receives a complete list of changed positions. The two strategies labeled “reuse storage” use the same wire format and retain the rows displaced by the preceding patch. The preflight and warmup steps populate this per-client buffer before measurement. The fresh variants allocate replacements for each request and release the displaced rows. The capped strategy starts discovery and calls `Delta::encode_if_sparse` with a budget of one eighth of the page, rounded down. On exceeding that budget the sender stops discovery and sends a full General frame. This fraction is a benchmark setting. The application chooses its own cutoff. Each trial alternates the inputs and checks both directions before timing. One fractional field changes in zero, one or all rows. With one row the last two cases are identical and measured once. A request uses a fresh revision pair and an existing client vector. These comparisons measure a full refresh strategy against an update strategy. They do not compare competing delta formats. A producer must still supply a stable selection, an exact base and an applicable revision.

**Copy controls** start with finished output. `copy_frame` copies an existing General frame into a fresh vector. `clone_rows` clones existing owned records, including their individual strings, then releases them. Its payload size is zero because it never uses a wire format. These controls help identify allocation costs and do not count as codec speedups. Other allocation strategies and machines may give different results.

The test creates and verifies frames before timing. Each process rotates the case order and alternates direction. After six warmups it records 101 samples per case, or 51 for 4,096 rows. A one-row sample contains 96 calls and a 16-row sample contains eight. Larger batches use one call per sample. Outputs pass through `black_box`. Times include the codec work and normal result disposal. Only the two explicit conversion cases include model projection. No database, transport or rendering is timed.

The additional binary control is [Postcard 1.1.3](https://docs.rs/postcard/1.1.3/postcard/). It uses a fresh vector or a reusable slice for writes. Both reading paths check for a trailing remainder. It uses the already agreed Rust types without carrying the CSF1 field descriptors. `postcard_x` compares the Postcard median to the row's median within each process. A value below one means Postcard was faster. The original 0.1 quantity scans omitted that control. For updates, `postcard_x` compares against a complete replacement sent with Postcard. For the copy controls it is diagnostic only.

The summary reports the median of the per-process medians. `p95_ns` is the median of per-process nearest-rank p95s. Ratios divide the JSON statistic by the corresponding binary statistic within each process before taking the median of those ratios. The result can differ from dividing the two displayed times. The minimum and count of runs at or above 10× expose variability. All byte counts include headers and descriptors.
