# A read-only inventory pilot

One [Rust record](../examples/inventory.rs) defines 13 fields. Python constructs synthetic parts using that schema. A local Rust child process relays bounded messages to Node, which uses the generated TypeScript client and renders a table viewport. The build also creates a standalone page for a browser. Neither path connects to an ERP, reads customer data, opens a listening socket or makes an inventory change.

## What we measured

**The matched end-to-end comparison did not reach 10× in any of the 36 cases in both studies.** The clearest use for this path was sending complete prepared pages. The native General route beat checked standard JSON in 35 of 36 cases in the primary study and 36 of 36 in the repeat. It beat checked orjson in 17 and 18 cases respectively. Tiny requests were often faster with an optimized JSON writer.

These results come from two 147,390-response studies on one Windows x64 laptop, with Rust 1.93.0, CPython 3.13.5, Node 24.11.0, orjson 3.13.0 and msgspec 0.23.0. Each pair below is **primary / repeat**. A gain below one means the named JSON route finished first.

| Task | Native General median in µs | p95 in µs | Gain vs standard JSON | Gain vs orjson |
| --- | ---: | ---: | ---: | ---: |
| Open one part | 196 / 172 | 346 / 354 | 1.13× / 1.14× | 0.95× / 0.94× |
| Open 16 parts | 251 / 218 | 475 / 393 | 1.45× / 1.44× | 1.06× / 1.03× |
| Open 200 parts | 650 / 584 | 918 / 910 | 2.60× / 2.62× | 1.49× / 1.46× |
| Construct and open 200 | 1,420 / 1,241 | 1,884 / 1,720 | 1.54× / 1.66× | 1.21× / 1.22× |
| One known replacement in 200 | 215 / 179 | 380 / 333 | 1.12× / 1.11× | 0.92× / 0.93× |
| Discover and send one in 200 | 326 / 280 | 515 / 484 | 1.00× / 1.07× | 0.91× / 0.94× |
| Eight known replacements in 200 | 248 / 210 | 415 / 388 | 1.28× / 1.31× | 0.99× / 0.99× |

The empty exchange alone took 134 / 120 µs. That explains how much of the time for a small request is outside the codec. A known single-row replacement was **7.60× / 7.85×** faster than resending the entire 200-row standard JSON page. Sending the equivalent JSON patch closed most of that gap.

### What to deploy first

Start with the existing route for small messages. Try the native General writer for a well-defined page when repeated schema validation and client decoding are material costs. Measure in the actual client. On a prepared 200-row page the Python native writer itself took 157 / 128 µs compared with 102 / 81 µs for orjson. The checked JavaScript reader took 261 / 232 µs for General and 583 / 521 µs for the orjson bytes. Without JSON row checks the complete orjson path took 712 / 627 µs. The portable Python General route took 4,721 / 4,291 µs. Keep it for compatibility and independent verification when speed matters.

When a trusted source already knows which rows changed, use replacements and retain a full-page recovery path. If a single request can replace many independent round trips, measure batching with both codecs. Account for the time to assemble the batch and for the slowest user-visible response. Do not extrapolate from this study to installed ERP latency.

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

The native writer uses the same Rust template codec as other dynamic adapters. The separate portable route exercises Python alone. Skip the native wheel, fast controls and package directory for a minimal portable run. A short smoke check can use `--runs 1 --samples 3`. The main benchmark compares General, which supports the native writer. All other layouts undergo correctness and size checks in the demo.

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

## Inspect saved evidence

Use only the Python standard library to verify both complete archives.

```sh
python tools/pilot.py --compare docs/measurements/pilot-primary docs/measurements/pilot-repeat
```

[Primary summary](measurements/pilot-primary/summary.csv) · [Primary setup](measurements/pilot-primary/study.json) · [Primary samples](measurements/pilot-primary/samples.csv.gz)

[Repeat summary](measurements/pilot-repeat/summary.csv) · [Repeat setup](measurements/pilot-repeat/study.json) · [Repeat samples](measurements/pilot-repeat/samples.csv.gz)

The reports include per-stage medians, paired gains over each JSON receiver mode and complete path p95. `vs_json` compares the same task. `vs_json_full` compares a patch against resending the page. The latter measures an update strategy. It is separate from the matched-format comparison.
