# Verification plan

The [first](https://github.com/Echo-Scorpion/Custom_Serializer/issues/1), [second](https://github.com/Echo-Scorpion/Custom_Serializer/issues/2) and [third](https://github.com/Echo-Scorpion/Custom_Serializer/issues/5) previews use the public interfaces below. Each test exercises an observable result using synthetic data.

## Paired timing evidence

Run `python -B -m unittest tools.test_tools` to check the benchmark and distribution tools. A synthetic comparison includes a ratio just below 10× that rounds to 10 at ordinary display precision. The [offline report](performance.md#inspect-two-studies-together) must retain the miss, check the summary against the raw samples, reject repeated processes and distinguish JSON from Postcard at both percentiles. In a second test, JSON and Postcard trade places between processes. Each reaches 10× separately while the fastest available control yields 9×. The tests also check the cap at 25 and 26 changes on a 200-row page and preserve older studies with a single control. CI also renders a checked study from the source tree.

## Checked Rust refreshes

Run `cargo test --locked -p serializer-bench --bin serializer-pages approval` for stale access, replay, reordered keys, malformed positions, incorrect totals, truncation and a successful retry. The [refresh study](performance.md#checking-a-rust-refresh) compares General, JSON and Postcard across 213 cases. CI runs `python tools/bench.py --approval --runs 1 --output target/approval-smoke` and `python tools/bench.py --verify target/approval-smoke`. The verifier requires a complete grid with identical packet lengths for the three stages of each change set and codec.

## Column inputs

Run `cargo test --all-features --test column_input` for dense and little-endian inputs, malformed presence and offset buffers, limit failures and recovery. The generated Python consumer builds the complete v1 fixture from packed columns. It has to match the golden bytes and pass independent Rust and TypeScript reads. Run `python tools/bench.py --columns --runs 1 --output target/columns-smoke` and `python tools/bench.py --verify target/columns-smoke` to check the 150 cases, including every control. The release-mode harness checks complete frames against the row writer before timing.

## Prepared pages

Run `python tools/bench.py --index --runs 1 --output target/index-smoke` and `python tools/bench.py --verify target/index-smoke` for all 125 index cases. The Postcard control checks the count, row boundaries and trailing bytes. Tests cover selection lengths on both sides of the 127-row count prefix boundary. The batch benchmark checks that streaming JSON and Postcard totals agree with the original JSON projection, Columnar view and input records. Fresh measurements require every control. Verification can also replay the two complete historical grids with their original summaries.

Run `python tools/bench.py --pages --runs 1 --output target/pages-smoke` and `python tools/bench.py --verify target/pages-smoke` for the same check as CI. Use an unused destination. The executable compares each output with its ordinary encoder before timing. It checks sorted, shuffled and repeated positions and verifies the original and updated bytes after a replacement. Timings on shared runners have no speed threshold.

Run `cargo test --locked --all-features --test directory` for storage-backed pages. The tests release the original frame, verify the requested offsets for every page, compare ordinary General and Compact encodings and reject oversized snapshots before any I/O. Denial, invalid lengths and interrupted reads must clear the output and permit a later successful read.

For blocking writes, run `python tools/bench.py --transport --runs 1 --output target/transport-smoke` and `python tools/bench.py --verify target/transport-smoke`. The loopback receiver checks every byte before replying. The verifier rejects mismatched lengths across the fresh, prepared, vectored and prebuilt paths, missing samples and repeated process data. The Rust tests also simulate interrupted writes, stalled sinks and errors after partial progress.

For a paired study collect two separate destinations with the same run count. `python tools/bench.py --compare FIRST SECOND` recomputes both summaries, rejects reused samples and counts gains over JSON within each operation. A prepared selection competes against prepared JSON. `same_codec_x` and `same_codec_p95_x` compare each codec with its own fresh write or rebuild. `fresh_json_x` and `fresh_postcard_x` compare against the matching ordinary operation. Keep these ratios separate when discussing gains from reuse.

| Interface | Detects | Outside its scope |
| --- | --- | --- |
| Record definition and derive | Invalid declarations, loss of field identity or meaning | Producer business rules |
| Typed encode and decode | Wrong values, malformed input, impossible payload lengths, excess allocation requests, incompatible schemas | Authorization and transport |
| Frame inspection and borrowed reads | Wrong offsets, lifetime, fixed lookup or selective access behavior | Application ownership policy |
| Snapshot and delta | Stale, corrupt or misdirected updates, partial application, storage reuse across changes | Upstream change tracking |
| Layout choice | Unsupported formats and loss of required constraints | Predicting time on a new machine |
| Portable vectors | Byte differences or conflicting accept and reject decisions across implementations | Full client integration |
| Clean consumer builds and packaging | Missing dependencies, feature interactions, incomplete archives | Registry ownership |
| Row iteration and stream reads | Delayed validation errors, short reads, invalid dimensions and buffer reuse | Transport timeouts |
| Named bindings and generated declarations | Mapping drift, integer precision, nulls, missing keys and unknown fields | Application-specific meanings |
| Inventory pilot | Agreed final state after refresh, rejection and recovery across processes | Live queries, access decisions and production latency |

Match source values, destination ownership and validation for performance claims. Distinguish controls that trust their source. For column writers and checked refreshes, measure those controls again with input validation enabled. Require the original and checked control to emit identical bytes. Report payload size alongside time. An improvement in one stage does not establish a gain for a complete application.

## Independent readers

The Rust example checks typed records against the frozen frames. Each reference implementation also constructs the original records independently, tests all truncation points and rejects damaged delta bases. A shared corpus flips the high and low bit of each byte separately, cuts frames at every position and appends surplus bytes. Rust, Python and TypeScript each report an independent decision for every case. A valid change must re-encode to exactly the same bytes. Use `python tools/interop.py --typecheck` to reproduce the comparison.

Use `python tools/interop.py --stress` to also test all eight bit positions in the frozen frames and 3,000 generated batches across four layouts. Each generated frame has six mutations. Each original must be accepted. For mutations every implementation must make the same decision and every accepted input must re-encode exactly. The generated cases exercise Unicode, nulls, omitted fields, integer limits, finite floating-point values and opaque bytes. The stress set overlaps the standard cases.

For each corpus input the Rust test driver also checks `decode_one` and `rows`. Direct reading must succeed exactly when the batch reader accepts one record. A complete row scan must agree with the full batch reader for every payload, including the values of all fields and the signs of zeroes. The public interface tests exercise every single-bit change to two one-row fixtures in each enabled layout.

## Named clients

`tools/clients.py` generates a separate Python and TypeScript consumer from a Rust record containing all scalar kinds. The clients reproduce frozen frames, templates and changes, then independently refresh the same starting page. For each message the verifier compares the entire resulting General snapshot or requires all readers to reject it. The normal run covers every truncation, trailing data and two bit changes per byte. The stress run covers all bit positions. Original packets must succeed. Truncation and surplus bytes must fail. The TypeScript pass also compiles positive and intentionally invalid uses of the generated declarations.

## Indexed reads

Each mutated General or Compact frame passes through the ordinary batch decoder and the row index. They must agree on acceptance. Any accepted index must return every requested record with the same field representations. Copying the full row range must reproduce the exact frame. Additional tests cover every contiguous subrange of a fixture, empty selections, maximum indices, storage limits, invalid last fields and reuse after a rejected range.

## Inventory pilot

The [pilot](pilot.md) opens pages, applies known and discovered replacements, rejects replays and short packets, and recovers from a missing revision. The Rust relay checks transport bounds. The independent typed verifier consumes complete captures and compares the canonical result to Python. The Node receiver compares records, packet bytes, revision and HTML against the controls. Tests for the timing report reject missing or duplicate samples, inconsistent sizes, impossible stage timings and a purported repeat that reuses the same samples.

A range reader assembles each complete selection and verifies its first and last visible rows. The tests include a short final chunk, an incorrect range, a wrong count, a stale revision and a truncated final reply. The batching report checks stage order, request counts, payload sizes and transport overhead. It tests grouping within the same writer separately from comparing writers at the same batch size.

The [column producer study](pilot.md#measure-python-and-typescript-column-producers) checks conversion from Python and JavaScript rows, reusable input buffers and independent output bytes. The same synthetic inputs must produce byte-identical JSON, General, Compact and Columnar values across both runtimes. The archive rejects mismatched offsets and frame byte totals, changed payload identities across producers, missing input inventories, missing samples and repeated process measurements. Each local build exercises the packaged writers.

The [checked refresh study](pilot.md#measure-checked-refreshes) measures the cost of the first authorized page, the next packet and acceptance in the same runtime. A key substitution must fail even when totals agree. A rejected update must preserve the old page and the ability to retry. The trial verifies the original and published pages after the clock stops, including Python scalar types. Comparison readers must block oversized first pages before approval. Run `python -m unittest tools.test_tools.RefreshEvidence` to check independent samples, byte agreement and the separate stage comparisons.

The [forwarding study](pilot.md#isolate-forwarding-and-reuse) checks a common generated source in Node and Python, verifies repeated positions and changed records, and rejects late invalid inputs. It tests exact retention of JSON escapes and independence from mutable inputs. Its archive verifier checks complete samples, input inventories, payload identities across backends, charged buffers and fresh processes in each runtime. A repeat of only the JavaScript measurements also invalidates a pair.

The offline browser test exercises the layout switch, filters, page navigation, update ordering, truncation, full recovery and narrow screens. It requires a local browser and treats network requests and JavaScript errors as failures. Run `node bindings/typescript/browser.mjs target/inventory.html msedge` after exporting the demo. Substitute `chrome` for Chrome.

## Releasing

The Rust archive tests check the gzip trailer and reject truncation, trailing bytes and a second gzip member. This includes a candidate whose inner and outer checksums both describe the longer file. The package builder isolates Cargo's archive output so a previous build cannot supply those extra bytes.

The portable wheel test builds equivalent archives with Windows and Unix permissions and metadata line endings, then requires identical bytes. It checks that normalization leaves Python source untouched. Verification recomputes every entry's SHA-256 and length in both kinds of wheel, including the empty type marker in the portable wheel. A missing or extra file fails the check.

The [assembly check](development.md#verify-the-release-across-platforms) rejects missing, duplicate or unsupported native targets, stale checksums and disagreement about any portable file. It also checks that a portable package contains exactly the shared files and its manifest. Check the actual release ZIP on each target before distributing it.

The Compact template tests compare dynamic Rust writes with typed bytes, including snapshots, limits and interrupted visits. They check borrowed ranges, transferred allocations, stale offsets after a rejection and the last field of an unselected row. Python checks integer boundaries, empty values, Unicode, omission and null across both backends. Each mutated General or Compact frame must give the same verdict through named decoding, validation and preparation. A successful relay must reproduce the complete input. Mixed-layout replacement and Compact delta payloads must fail.

The native release gate builds an extension from the checkout and again from the unpacked source archive. The second build uses a fresh target directory and the same pinned tools. The check covers the entire wheel, including the platform library, dependency inventory, entry metadata and checksums. It catches changes to Cargo's identity for a path dependency when the checkout moves. The standard tooling tests also check that the staged dependency stays inside its workspace with the same source files, locked versions and features.

The standard benchmark, change-budget sweep, single-record study, index study, prepared pages, inventory pilot and [batching study](batching.md) each have a pair of sample archives. The summary verifier checks case coverage, sample counts, identical message sizes for direct and vector reads, consistent sizes across equivalent delta strategies and the full-page fallback above the cutoff. All seven comparisons run against the files unpacked from the release candidate. Each comparison rejects identical process samples even if a copy has different gzip metadata, line endings, case order or run numbers. The check can detect reused samples. It cannot prove how measurements were collected.

The timing tool keeps integer nanoseconds for each batch of calls. It compares the median and p95 as exact ratios before rounding for display. A regression test covers a 96-call sample where dividing the two durations by 96 before calculating the ratio would incorrectly classify an exact 10× as a miss.

## Hosted checks

The [CI workflow](../.github/workflows/ci.yml) runs on public branch pushes and pull requests. It checks public visibility before allocating any runners. The standard seven jobs have read-only repository access.

| Jobs | Coverage |
| --- | --- |
| Rust on Linux stable and 1.85.0, Windows stable | Locked workspace tests with all features. Stable Linux also builds optimized examples. |
| Quality on Linux | Rust 1.93.0 formatting, Clippy, docs, both introductory examples and the minimal and optional feature checks. Run `python tools/check.py --matrix-only` to reproduce the feature matrix. |
| Portable on Linux | Python 3.13, Node 24, Ruff, `python -B -m unittest tools.test_tools`, cross-language vectors, types, benchmark checks, offline report, extracted source, seven archived study pairs, installed packages and the Chrome replay. |
| Native on Linux and Windows | Native formatting and Clippy, client installation, pilot checks and browser replay with Python 3.13 and Chrome on Linux or Python 3.14 and Edge on Windows. |

Choose **Actions → CI → Run workflow** on the revision to check for an extended run. This adds an eighth job for Windows with Python 3.13. It also exercises the stress corpus and installed consumers, verifies quick, single-record and change-budget smoke results, and rebuilds all three native wheels from extracted source. Each runner verifies its own bundle without uploading it. The version argument selects the local rebuild checks and creates no Git tag.

Record the commit and the jobs that actually ran. Skipped jobs provide no test result. Timings on shared runners have no speed threshold. See [cross-platform assembly](development.md#verify-the-release-across-platforms) for comparing complete bundles separately.
