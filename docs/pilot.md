# A read-only inventory pilot

One [Rust record](../examples/inventory.rs) defines 13 fields. Python constructs synthetic parts using that schema. A local Rust child process relays bounded messages to Node, which uses the generated TypeScript client and renders a table viewport. The build also creates a standalone page for a browser. Neither path connects to an ERP, reads customer data, opens a listening socket or makes an inventory change.

## What we measured

**None of the 36 end-to-end cases reached 10× against matched JSON in either study.** Native General finished ahead of checked standard JSON in 35 and 34 cases. In each study, it beat checked orjson in 18 cases and checked msgspec in 19. Complete prepared pages benefited most. Tiny requests were often faster with an optimized JSON writer.

These results come from two 147,390-response studies on one Windows x64 laptop, with Rust 1.93.0, CPython 3.13.5, Node 24.11.0, orjson 3.13.0 and msgspec 0.23.0. Each pair below is **primary / repeat**. A gain below one means the named JSON route finished first.

| Task | Native General median in µs | p95 in µs | Gain vs standard JSON | Gain vs orjson | Gain vs msgspec |
| --- | ---: | ---: | ---: | ---: | ---: |
| Open one part | 187 / 204 | 346 / 366 | 1.13× / 1.05× | 0.88× / 0.92× | 0.93× / 0.87× |
| Open 16 parts | 234 / 244 | 424 / 412 | 1.51× / 1.43× | 1.07× / 1.09× | 1.10× / 1.11× |
| Open 200 parts | 615 / 642 | 903 / 976 | 2.41× / 2.43× | 1.42× / 1.38× | 1.47× / 1.46× |
| Construct and open 200 | 1,318 / 1,389 | 1,797 / 1,901 | 1.60× / 1.64× | 1.22× / 1.17× | 1.28× / 1.27× |
| One known replacement in 200 | 214 / 227 | 359 / 421 | 1.09× / 1.05× | 0.92× / 0.91× | 0.92× / 0.91× |
| Discover and send one in 200 | 296 / 310 | 486 / 481 | 1.04× / 1.05× | 0.93× / 0.95× | 0.96× / 0.95× |
| Eight known replacements in 200 | 234 / 248 | 453 / 402 | 1.28× / 1.27× | 0.98× / 1.00× | 1.04× / 1.02× |

The empty exchange alone took 131 / 141 µs. Sending one known replacement was **7.03× / 7.00×** faster than resending the entire 200-row standard JSON page. Sending the equivalent JSON patch closed most of that gap.

Across the 20 paired processes, opening a prepared 200-row page with native General beat checked orjson every time at both the median and p95. The per-process median gains ranged from 1.32× to 1.52×. Opening one part beat orjson in three of 20 processes by median. Sending one known change in 200 beat the corresponding orjson patch in only one. All losses to checked standard JSON in the summary tables occurred on patches with no changed rows.

### What would a 10× response require?

For a prepared 200-row page, standard JSON took 1,494 / 1,607 µs. Tenfold improvement would require about 149 / 161 µs in total. Even with zero time for the binary writer and reader, the remaining measured work took 219 / 234 µs. Opening a single part left 153 / 162 µs of other work for a budget of about 21 / 21 µs.

This sensitivity check subtracts the measured Python write and JavaScript read intervals from the same individual response. The `other_us` column summarizes the remaining time. It includes preparation, dispatch, transfers and HTML. The `zero_codec_ge10_runs` column counts process medians that would fit one tenth of checked standard JSON time with everything else held fixed. **None of 720 General process medians** fit that budget across both studies. These estimates assume unchanged message sizes and scheduling. They do not predict a different transport or replace the measured gains.

### What to deploy first

Keep the existing route for small messages until an in-application measurement supports changing it. Try native General for prepared pages where checked client decoding matters. On the 200-row page the native Python writer took 145 / 156 µs compared with 84 / 89 µs for orjson. The checked JavaScript reader took 248 / 259 µs for General and 554 / 574 µs for the orjson bytes. Without JSON row checks the complete orjson path took 668 / 711 µs. The portable Python General route took 4,438 / 4,580 µs. It remains useful for compatibility and independent verification.

When a trusted source already knows which rows changed, use replacements and retain a full-page recovery path. For known selections, compare [individual requests, grouped ranges and a full page](batching.md) using the same request schedule for each writer. Account for the time to assemble the batch and for the slowest user-visible response. Do not extrapolate from this study to installed ERP latency.

## Try it on a checkout

Use Rust 1.85 or later, Python 3.11 or later, and Node 24. Run these commands from the repository root.

```sh
python tools/pilot.py --debug
npm ci --ignore-scripts --prefix bindings/typescript
python tools/pilot.py --debug --demo target/inventory.html
```

The first check uses the dependency-free clients, including all four layouts. The second compiles the generated client and embeds it with the verified packets. Open `target/inventory.html` in a current browser. No server is needed. Choose a new path to build the demo again.

1. Start at revision 17 and change the layout. Each switch restarts the same selection of 200 parts.
2. Apply a delivery. Part P-00200 gains seven units, and the view filters to the updated part. Apply the next delivery to change eight parts. Select **All parts** to see unchanged records too.
3. Reset and skip an update. The client rejects a delta based on revision 18 while holding revision 17. Recover with a complete snapshot at revision 19. The inventory matches the two successful deliveries.
4. Try truncation at any step. The client must reject a short message without advancing. The size display always describes the last **accepted** packet.

Python generates the fixture. Rust independently decodes each path and compares the resulting canonical snapshots. The browser runs the actual decoder on each operation. It does not start Python or Rust. A generated `CSS1` snapshot carries the selected layout. A `CSD1` delta always contains General replacement rows. The single replacement is 329 bytes, slightly larger than the matched 312-byte JSON patch. The complete General snapshot is 19,284 bytes compared with 46,262 bytes for compact UTF-8 JSON. Sizes include the protocol headers and exclude transport framing.

## Measure the application path

Use a clean CPython environment with the [pinned build requirements](../tools/build-requirements.txt). Install the npm tools as above. For the measurements below leave other builds stopped and omit `--debug`.

```sh
python -m pip install --only-binary=:all: --no-deps -r tools/build-requirements.txt
python tools/client_packages.py --native --stress --output target/clients
python tools/pilot.py --native --packages target/clients --fast-json --output target/pilot-a
python tools/pilot.py --native --packages target/clients --fast-json --output target/pilot-b
python tools/pilot.py --compare target/pilot-a target/pilot-b
```

The native writer uses the same Rust template codec as other dynamic adapters. The separate portable route exercises Python alone. Skip the native wheel, fast controls and package directory for a minimal portable run. A short smoke check can use `--runs 1 --samples 3`. The main benchmark compares General. The [forwarding study](#isolate-forwarding-and-reuse) also measures Compact. All four layouts undergo correctness and size checks in the demo.

| Task | Work included |
| --- | --- |
| Open | Send and read an already projected full selection at revision 17. |
| Fresh | Construct fresh dictionaries and text first, then do the same open. |
| Full | Send the entire prepared page at revision 18 to a receiver holding revision 17. |
| Known | Send the complete prepared list of positional replacements. |
| Discover | Compare the prepared dictionaries to identify differing rows, then send the replacements. |

The cases use 1, 16 and 200 records. Each selection has its own authorized stream ID. The [request definitions](../tools/pilot_protocol.py) supply the same workload, writer and stream identifiers to the producer and receiver. Refreshes cover no changes, one change, eight where possible and all rows. The fixture changes exact integer quantities at equally spaced positions, ending at the last row. Discovery uses dictionary equality on this specific fixture. In a general adapter use a comparison that preserves the contract, including numeric types and signed zeroes. The demo's second delivery changes the last row again. Each timed refresh starts from the same original page and performs one independent refresh.

### Controls and sampling

- The JSON writers are CPython `json.dumps` with compact separators and UTF-8, orjson and msgspec. Each uses the same records and equivalent stream, revision, count and index rules. The checked JavaScript reader validates the known record types, presence rules and text lengths. The `-basic` controls skip the per-record validation and retain the envelope checks. The binary path always checks the schema and cells.
- JSON and binary requests use the same persistent pipes and an eight-byte request. A 28-byte reply prefix contains the payload length and stage counters. A standalone empty exchange measures dispatch and scheduling with no payload, parsing or rendering. It is a reference point. No overhead is subtracted.
- Each study has ten independent process sets. Each set runs four shuffled warmup rounds and 51 measured rounds in a deterministic shuffled order. One round contains 36 workloads, eight routes and one empty exchange. The harness checks the resulting records, revision, HTML and emitted bytes outside the timer for every response. It uses the portable writer as the binary byte reference.
- Each total starts just before issuing the request and ends after producing the same HTML string for the final 16 records or fewer. Python preparation and writing are **inside** the Rust relay interval. That interval runs from forwarding the request to reading the full response. The outer Node timer also includes the Node and Rust pipe transfers, client decoding and HTML. Adding every column double-counts work.
- Each process reports a median and a nearest-rank p95. The tables use the median of each statistic across processes. A gain is the median of the ratios within paired processes. Rounding or dividing displayed times can give a different value. The verifier recomputes the summaries and tests the threshold before rounding.
- This is a local IPC measurement on synthetic data. It excludes process startup, a database query, business validation outside the serializers, user authentication, Tauri and React, DOM layout and screen painting. The real browser checks test behavior and responsive layout separately.

## Measure Python and TypeScript column producers

```console
python tools/pilot.py --native --packages target/clients --fast-json --columns-output target/columns-a
python tools/pilot.py --native --packages target/clients --fast-json --columns-output target/columns-b
python tools/pilot.py --verify target/columns-a
python tools/pilot.py --compare target/columns-a target/columns-b
```

This is a producer-only study. The Rust generator supplies a trusted schema for a short key and for the same 13-field stock record used in the inventory path. In each run, a fresh Python process and a fresh Node process take turns going first. Each interleaves its own writers over 1, 16, 200, 500 and 2,048 records. Timings include allocating the returned bytes. The timer stops before verifying every byte. Each case also runs an independent read or checks a reference frame before measurement. To run from a source checkout without optional packages, omit `--native`, `--packages target/clients` and `--fast-json`.

| Source | What the producer receives | Work included |
| --- | --- | --- |
| `rows` | Ordinary dictionaries or objects | General and Compact encode records. The standard Columnar writer visits records by column. Packed paths first validate the rows, gather all fields, build presence tags and offsets, encode text and pack integers |
| `ready` | Dense little-endian byte buffers | The column writers bind, check and write the existing columns. The source has already supplied row order and presence |

The controls receive the original rows or the same packed values, offsets and tags. JSON includes UTF-8 output and, for ready buffers, base64 conversion. Python MessagePack and Node's built-in `v8.serialize` consume binary data. On ready inputs each control includes the count, field IDs and kinds with the buffers. The checks recover every buffer and reproduce the original records. Each control runs twice. The original trusts the supplied values. Its `.checked` companion validates row or buffer contents on every invocation, including types, byte limits, offsets, presence states and UTF-8 boundaries where applicable. Both must produce identical bytes. The Columnar writer always checks its inputs. Staging from rows checks the source values before a conversion can truncate integers or replace text. V8 is a Node performance control for a binary object representation. The interoperable frames use CSF1. The `copy` and `js-copy` measurements each copy an existing frame into independent storage and have no target score.

`--fast-json` adds orjson, msgspec JSON and msgspec MessagePack to the default Python JSON control. Node always uses JSON and V8. The reporter selects the fastest control **in the same runtime** within each process, separately for median and p95. `vs_best` preserves the trusted-input comparison. `vs_checked` compares writers that check the source. `vs_fastest` uses whichever of those controls was fastest in each process. Require the last comparison for a gain across both sets of controls. The JSON-only, MessagePack and V8 ratios are available separately. All packed writers must agree byte for byte with ordinary Columnar for both sources. The verifier also matches General, Compact and JSON output across runtimes. It accepts both earlier Python-only and two-runtime archives for replay. Those archives scored only the trusted controls. Compare two archives from the same design and client build.

The `buffers` column counts packed input bytes, excluding backing-store slack, object and allocator overhead. `vs_staged` compares the cost of supplying rows and gathering columns with the cost of invoking the same writer from ready buffers. Only a producer that already supplies columns can take that saving. Include query, ordering, transfer, recovery and reader costs separately before choosing a path.

## Measure checked refreshes

```console
python tools/pilot.py --native --packages target/clients --fast-json --refresh-output target/refresh-a
python tools/pilot.py --native --packages target/clients --fast-json --refresh-output target/refresh-b
python tools/pilot.py --verify target/refresh-a
python tools/pilot.py --compare target/refresh-a target/refresh-b
```

For a portable smoke test, run `python tools/pilot.py --debug --runs 1 --samples 1 --refresh-output target/refresh-smoke`. Use independent output directories. The default study runs ten fresh processes in each language, with four warmups and 51 timed observations per case. Within each process the scheduled order changes on every pass.

This study asks how much work an application can safely reuse after accepting one complete page. The producer already knows the changed positions. Each trial starts from a new receiver and a complete, previously encoded page of 1, 16, 200, 500 or 2,048 records. It checks stable ordered keys and eight aggregates on first load. The second packet is independently encoded each time, including on an exact repeat. The source holds the same scope and ordering across the two deliveries.

| Delivery | Second packet |
| --- | --- |
| `repeat` | Identical full bytes at the original revision |
| `empty` | A newer revision with zero replacements |
| `one`, `few`, `half`, `all` | One, four, half or all records replaced in a delta. The one-record case uses only `one` |
| `replace` | A newer full snapshot of the changed page |

Every receiver uses the same synchronous approval rule. `scan` revisits the entire proposal. `adjust` retains the previously checked totals, subtracts the old contributions at the supplied positions and adds the replacements. It still checks the full proposal on a complete replacement. Both policies check the active authorization, stream, count, revision and keys before approving the page. The eight quantities are on hand, allocated, incoming, on-hand value in cents, active count, missing count date, absent note and null note. The fixture changes both values and optional state. The target totals come from the source records independently of the decoder.

The Python controls include the standard library plus orjson, typed msgspec JSON and typed MessagePack when `--fast-json` is enabled. Node uses JSON and trusted local V8 packets. The controls know whether to expect a complete page or a delta. They validate the same row fields and limits, keep the prior page private or frozen and recognize exact repeats. JSON uses revisions within the exact integer range of both runtimes. V8 is local to Node. General and Compact are the initial layouts. Both use General in a delta.

For an empty delta, every receiver can retain the original row sequence. For an all-row delta, each can use a new sequence without copying the previous references. A partial change on a flat page copies references to unchanged records. Python readers can copy one approved row directly. All routes still check every supplied replacement, including positions and payload lengths where present. The study charges these checks and the approval callback to the second delivery.

The `refresh-v3` study also measures Python receivers marked `.sparse` at 200, 500 and 2,048 rows. They share unchanged groups across revisions. Both the named client and the independent JSON and MessagePack receivers can do this. All original flat controls remain eligible. Compare the same task and layout with and without `.sparse`. Check first load, sparse approval and dense updates separately. The earlier `refresh` and `refresh-v2` archives still verify with their original designs.

The original control writers trust the known synthetic source. The `.checked` writers also validate the fields and the supplied stream, revision and edit positions. They share the same wire form and receiver. The named binary writer always validates its input. These comparisons cover ordinary data objects on the shared numeric domain. They do not establish equivalent handling of arbitrary JavaScript accessors, nonstandard objects or large JSON integers.

| Report field | What it charges |
| --- | --- |
| `seed_bytes`, `prepare_us` | First packet size, receiver creation, full decoding and initial authorization. The first packet already exists |
| `bytes`, `write_us` | Second packet size and encoding from the provided records or sorted changes |
| `median_us`, `p95_us` | Checking the second packet, proposing the page, application approval and advancing the receiver |
| `copy_us`, `copy_p95_us` | After approval, copy every row into a fresh mutable result. This local step has zero transfer bytes. The update and setup totals exclude it. |
| `combined_us`, `with_setup_us` | Writing plus approval, then the same two stages including the first load. Each total uses the individual trial's times |
| `vs_scan` | Approval speedup over scanning the same representation |
| `vs_best`, `vs_checked`, `vs_fastest` | Approval vs controls with trusted source inputs, checked source inputs and the fastest of both. All receivers check their inputs. Ratios below 1 favor a control |
| `write_`, `prepare_`, `combined_`, `with_setup_`, `copy_` | The same comparisons for each named stage. Each selects the fastest control for that entire stage |

The median and p95 comparisons choose their controls separately within each process. A 10× result needs both independent studies to meet the threshold. The raw samples also carry each packet's size and a 64-bit content fingerprint. The verifier checks agreement across policies, implementations and compatible wire layouts. Outside timing, both the original and the accepted page must match independent copies of the expected records and metadata. Python checks scalar types as well as equality. Preflight tests also block an oversized page before application approval. Preflight tests reject a wrong key with unchanged totals, incorrect values, revoked access and truncation, then retry from the previous revision.

No network, database lookup, change discovery, external authorization call or display is timed here. A real integration must recheck live scope and freshness at publication and drop state on a scope change. Measure any copy the caller wants to keep. Use the [checked receiver example](../bindings/README.md#check-a-candidate-before-retaining-it) for the ownership contract.

### Check retained memory

Run each storage mode in a fresh Python process from the repository root.

```console
python tools/retained.py --rows 8192
python tools/retained.py --rows 8192 --sparse
```

The optional storage path adds about 3.1 KB of Python source to the shared module on both backends, with no new dependency. This measures uncompressed source against `09357eb`. Wheel sizes also depend on the build and compression settings.

The probe uses the checkout's Python source. Add `--native` with a matching installed native extension. Compare runs with identical packet hashes, row counts, backend and Python version. It keeps the initial page plus 64 approved single-row revisions, then verifies every saved page. Inputs and result slots already exist when tracing starts. `initial_bytes` is the live allocation after the first load. `history_bytes` is the additional live allocation after all updates. Both use Python's `tracemalloc` after collection. Measure total process memory separately if native allocations matter.

In a local CPython 3.13 comparison, 8,192 rows took about 4.23 MB of extra traced allocations with flat storage and 0.135 MB with block sharing. The shared receiver needed roughly 6 KB more for the initial page. At 500 rows, extra history storage was 0.286 MB and 0.072 MB respectively. Both Python backends showed this pattern. A client keeping only the latest snapshot can release older revisions. Use the timed refresh report for latency.

## Isolate forwarding and reuse

Use the same installed packages in two separate runs. For a quick check from source, omit `--packages`, `--native` and `--fast-json`, and pass `--runs 1 --samples 3`. The full build also runs a short check against the installed clients.

```console
python tools/pilot.py --native --packages target/clients --fast-json --forward-output target/forward-a
python tools/pilot.py --native --packages target/clients --fast-json --forward-output target/forward-b
python tools/pilot.py --verify target/forward-a
python tools/pilot.py --compare target/forward-a target/forward-b
```

This study times one operation inside one runtime. It excludes process start, the relay, application authorization, rendering and transport. Each run starts fresh CPython and Node processes and alternates which goes first. Each process shuffles the operations, runs four warmups and measures single calls in nanoseconds. Checks of the returned values run after each timer stops. The sizes are 1, 16, 200, 500 and 2,048 source rows. The Rust example generates both clients for a short SKU and for the 13-field inventory record.

| Task | Timed work | Meaning of `bytes` |
| --- | --- | --- |
| `encode` and `decode` | Write a bare frame from trusted rows or decode one into named records | Full frame |
| `validate` | Check the entire input and return the count | Full frame |
| `prepare` and `capture` | Prepare named records or retain a checked incoming frame, then build both page orders | Full frame |
| `window` | Send the central 500 rows or the entire source if smaller | Complete snapshot |
| `scatter` | Send up to 200 positions with stride 137, starting at the last row and repeating that row at the end | Complete snapshot |
| `fresh_window` and `fresh_scatter` | Write the same snapshots from lists already selected for the encoder | Complete snapshot |
| `refresh_one` and `refresh_all` | Prepare a known last-row change or a full replacement, install it on an immutable batch and write the full revision | Complete inventory snapshot |

### Read the comparison

The JSON writers receive identical trusted objects and skip schema checks on writes. Readers check field types, required keys, nulls, absence and byte limits. The optional msgspec reader uses a compiled schema. Its count check can use typed structs. A complete Python decode still returns dictionaries. The JSON control parses a full incoming array before indexing it. For these flat compact records it finds the unescaped first key of each object directly in the UTF-8 input. It retains a contiguous block and four-byte offsets. This shortcut relies on the fixed fixture order. It has no role in reading arbitrary JSON or in the client library.

Each prepared path retains one complete payload. `retained` charges the batch data and offset buffers, including spare capacity reported by the client. It excludes page orders, object and allocator overhead, transient copies and any shared Node buffer pool outside the visible byte range. Zero means that the operation does not create a retained batch for this measurement. `fingerprint` records the first eight bytes of a SHA-256 digest to catch accidental mismatches across writers. Tests also compare every emitted payload in full against its reference. The fingerprint confers no authority.

For each operation, aggregate the within-process median and nearest-rank p95 separately. The report shows the median of those process values and the median of paired ratios. Ratios above one favor the row under study. `vs_best_json` and `p95_vs_best_json` select the fastest enabled JSON control in the same process for that statistic. `vs_general` uses General from the same backend. `vs_portable` compares the extension with portable Python in the same layout. `vs_fresh` compares repeated output with encoding the equivalent selected list again. The paired report tests 10× before rounding and requires both studies to pass.

`payback_reads` divides preparation time by the per-request saving over the same fresh writer and rounds up. It charges setup for both orders even when only one is used. Nonpositive savings count as infinite. The reported upper middle trial requires a majority of processes to recover setup by that read count. This estimate assumes stable selections, a valid grant and no intervening revision. Recheck authorization on every real read.

## Inspect saved evidence

Use only the Python standard library to verify both complete archives.

```sh
python tools/pilot.py --compare docs/measurements/pilot-primary docs/measurements/pilot-repeat
python tools/report.py --pilot-pair docs/measurements/pilot-primary docs/measurements/pilot-repeat --pilot-pair docs/measurements/batch-primary docs/measurements/batch-repeat --output target/clients.html
```

Open the new HTML file locally. Choose **Inventory** to see the full request or **Paging** to include all requests for a range. Expand a row to inspect time, bytes and process counts for both studies. The report never overwrites a file.

Use one `--pilot-pair A B` per study, including forwarding, Columnar or refresh. Add `--pair A B` for each Rust study. Both folders in a pair must have the same design, clients and runtime versions and contain independent samples. The report requires recorded runtime versions, build profile and client settings. It verifies the compressed samples, checks for reused process timings and rebuilds each summary. Changing an empty exchange or first-page time cannot make reused totals count twice. It includes only comparison data in the HTML. The bundled archives represent the releases in their own `study.json`. For current timings, run the corresponding commands twice with fresh output directories.

The default control is the fastest matched path in each process, selected separately for median and p95. Basic JSON readers are available individually and skip record validation. Inventory, paging and forwarding JSON writers trust the source. Older Columnar and refresh archives include only trusted control writers. For newer archives, choose **Checked writers** or **Trusted writers** to isolate source validation. The first load and approval clocks exclude writing. Receivers still check their inputs. A dash for bytes means that eligible controls use different packet sizes. Select an individual control to see its bytes.

Each gain uses the median of within-process ratios. The chart shows the smaller gain across studies. A row passes only if both studies reach 10× for both median and p95 before rounding. Debug profiles, single-process pilots and pilots with fewer than 20 samples per process are marked as quick checks.

[Primary summary](measurements/pilot-primary/summary.csv) · [Primary setup](measurements/pilot-primary/study.json) · [Primary samples](measurements/pilot-primary/samples.csv.gz)

[Repeat summary](measurements/pilot-repeat/summary.csv) · [Repeat setup](measurements/pilot-repeat/study.json) · [Repeat samples](measurements/pilot-repeat/samples.csv.gz)

Expand an Inventory row for a sensitivity check. For each response, subtract only its writer and reader time. The report compares the median of what remains in each process with one tenth of the selected control’s median. This estimates whether changing only the codec could suffice if everything else stayed fixed. The empty exchange is a separate measurement. These figures cannot isolate a cause on their own.

The reports include per-stage medians, paired gains over each JSON receiver mode and complete path p95. `vs_json` compares the same task. `vs_json_full` compares a patch against resending the page. The latter measures an update strategy. It is separate from the matched-format comparison.
