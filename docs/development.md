# Build and verify

Run commands from the repository root. Install Rust with Cargo, rustfmt and Clippy. The workspace supports Rust 1.85 and later. The quality workflow uses 1.93.0 for stable lint and formatting rules. The portable checks use Python 3.11 or later, Node 24 or later and npm. Local scripts default to one Rust build job to limit peak memory. Use `--jobs 4` on a larger machine.

## Common commands

```sh
cargo build --locked
cargo run --locked --example parts
python tools/check.py --quick
npm ci --ignore-scripts --prefix bindings/typescript
python tools/check.py --typecheck
python tools/check.py --typecheck --stress
python tools/bench.py --runs 5
python tools/bench.py --sweep --runs 5
python tools/bench.py --single --runs 5
python tools/bench.py --index --runs 10
python tools/bench.py --pages --runs 10
python tools/bench.py --transport --runs 10
python tools/bench.py --revisions --runs 10
python tools/bench.py --approval --runs 10
python tools/bench.py --exclusive --runs 10
python tools/bench.py --validation --runs 10
python tools/report.py --pair docs/measurements/pages-primary docs/measurements/pages-repeat --pilot-pair docs/measurements/pilot-primary docs/measurements/pilot-repeat --output target/pages.html
python tools/pilot.py --debug --demo target/inventory.html
python tools/pilot.py --batch-output target/grouped-reads
python tools/pilot.py --forward-output target/forwarding
python tools/pilot.py --columns-output target/columns
python tools/pilot.py --refresh-output target/refresh
```

## Choose a check

| Goal | Command | Coverage |
| --- | --- | --- |
| Check an edit | `python tools/check.py --quick` | Formatting, workspace tests and both usage examples |
| Check optional features | `python tools/check.py --matrix-only` | Minimal build tests and the feature matrix |
| Check benchmark inputs | `cargo test --locked -p serializer-bench` | The workspace benchmark targets and their setup assertions in a development build |
| Try a timed run | `python tools/bench.py --quick --runs 1` | One optimized run on a 200-row page with fewer samples |
| Rehearse the release checks | `python tools/check.py --typecheck --stress` | Workspace tests, Clippy, build matrix, docs, tooling tests and portable codecs including generated and mutated inputs |

Use `--offline` after fetching Cargo dependencies. Type-checking uses the TypeScript installation from the npm step. CI also checks Python formatting and lint with Ruff 0.17.8 using the repository's `ruff.toml`. The Rust build and ordinary tests do not require npm. To run the portable tests alone, use `python tools/interop.py --stress`.

## Optimized builds

Use `cargo build --locked --release` for an optimized library. The workspace requests thin link-time optimization and one code generation unit in release builds. Consumers control their own release profiles. Measure their actual compiler and target before changing their settings.

The benchmarks live in a separate workspace package. The Python driver builds only the requested executable. The batch and update studies use `serializer-bench`. The `--single` study uses `serializer-single` and `--index` uses `serializer-index`. The page, revision, checked refresh, exclusive edit and loopback transport studies share `serializer-pages`. The transport study requires access to IPv4 loopback. They use the same [sample order and timer](../benchmarks/src/shared.rs). The checked refresh uses its own [eight-field stock record](../benchmarks/src/approval/stock.rs).

On a memory-constrained computer, start with the development tests. A short timed run still builds an optimized executable on first use. To compile before taking measurements, build each target separately with `cargo build --release --locked -j 1 -p serializer-bench --bin serializer-bench` and then `cargo build --release --locked -j 1 -p serializer-bench --bin serializer-single`. Let other builds finish before timing. Keep the same profile and target across comparisons. The [performance guide](performance.md) describes the full studies.

## Consumer features

```toml
[dependencies]
custom-serializer = { path = "../Custom_Serializer", default-features = false, features = ["derive", "columnar"] }
```

General, primitive field types, bounds, limits, explicit selection and compatibility reads are always available. `derive` adds the procedural macro. `fixed`, `compact`, `columnar` and `delta` enable independent capabilities. The delta implementation requires only General. Use `bindings` for typed Python and TypeScript source generation and the checked runtime `Template`. Enable `compact` alongside it for dynamic Compact reading, indexing, preparation and writing. Add `delta` for dynamic snapshot and replacement writers. Delta replacements always use General. The derive macro expects the crate name `custom_serializer`. A consumer that renames the dependency can provide that name with a crate alias.

The Rust library never launches an interpreter or accesses a service. To build only the library with its core implementation, use `cargo build --locked -p custom-serializer --no-default-features`.

## JSON interoperability

Use the `serde` feature for applications that already use [Serde](https://serde.rs/field-attrs.html). Add `serde` with its `derive` feature and the application's JSON library to the consuming crate. The binary library uses only [the core traits](https://docs.rs/serde_core/latest/serde_core/) when this option is selected.

```rust
use custom_serializer::{BoundedText, Presence, Record};
use serde::{Deserialize, Serialize};

#[derive(Record, Serialize, Deserialize)]
#[record(id = 711, version = 1)]
struct Part {
    #[field(id = 1)]
    code: BoundedText<6>,
    #[field(id = 2)]
    #[serde(default, skip_serializing_if = "Presence::is_missing")]
    quantity: Presence<i32>,
}
```

`default` maps an absent property to `Presence::Missing`. The skip rule omits it on output. Serializing a standalone missing value fails to prevent loss of that distinction. Null and zero remain distinct. `BoundedText` enforces its own byte capacity on both paths. The `field` attribute, numeric IDs and application adapters belong to the binary codec. Any extra JSON rules, names, number policies and version negotiation remain part of the existing JSON contract. See the [consumer test](../benchmarks/src/serde_tests.rs).

## Complete distribution

Use a clean Python environment. Install the pinned build tools and benchmark controls there. These commands build and check the packages locally. Registry publication is disabled.

```sh
python -m pip install --only-binary=:all: --no-deps -r tools/build-requirements.txt
npm ci --ignore-scripts --no-fund --no-audit --prefix bindings/typescript
cargo fetch --locked
cargo fetch --locked --manifest-path bindings/native/Cargo.toml
python tools/build.py --offline --output target/local-release --native --stress --fast-json --browser msedge
```

Select `--browser chrome` for installed Chrome. The browser uses a new headless, offline profile. Omit the flag to skip only the real-browser check. The optional native build uses the running CPython interpreter and its local platform. On Linux, install a C linker and Python development files. On Windows, use the matching MSVC build tools. Installations of the staged packages are temporary. The TypeScript compiler, formatter and Playwright driver are development-only dependencies.

One isolated consumer tests five paths. The full and incremental pilot, [grouped range reader](batching.md), [forwarding](pilot.md#isolate-forwarding-and-reuse), [column writers](pilot.md#measure-python-and-typescript-column-producers) and [checked refreshes](pilot.md#measure-checked-refreshes) each verify reports and final values. It uses a debug relay for untagged builds and a release relay for tagged builds. Use the [pilot commands](pilot.md) to measure release performance. `--clients-only` exercises the client paths without assembling a source distribution. `--native` adds the native wheel. `--fast-json` expects orjson and msgspec in the build environment.

The output has `clients/`, `source/`, `smoke/`, `batch-smoke/`, `forward-smoke/`, `columns-smoke/`, `refresh-smoke/`, `inventory.html` and `candidate/`. The candidate directory holds one platform-specific or portable ZIP and an outer SHA256SUMS. Compare that digest against the file from a trusted release location. Then check the embedded inventory and hashes from a trusted checkout with `python tools/candidate.py --verify PATH_TO_ZIP`. The source and client directories retain separate checksum lists. Do not reuse an existing output directory.

For a byte-for-byte check of the portable ZIP, use the same commit, Rust toolchain, pinned Python packaging tools and npm version. The portable wheel builder checks the backend's file hashes, uses LF for package metadata, fixes ZIP modes and timestamps, and rebuilds the RECORD checksums. The portable wheel contains the same Python code on Windows and Linux.

The native extension is platform-specific. Use the same OS, ABI, compiler and linker to reproduce it. Keep its wheel with the matching client version.

Add `--tag v0.3.0` to the command above to check the version and run the release gates locally. This flag creates no Git tag. With `--native` the build compiles the extension a second time from the extracted source ZIP with a fresh Cargo target directory. A single byte of difference in the wheel fails the release. To check an existing set of clients independently, use a new output folder for the source archives.

```sh
python tools/package.py --offline --output target/rebuilt-source --reproduce-native target/local-release/clients
```

Cargo can include the location of a path dependency outside its workspace in the crate's build identity. The native wheel builder stages the Rust library under the extension's temporary workspace and preserves both manifests' dependency choices and the extension's lockfile. It also remaps source paths, normalizes the software bill of materials and fixes archive timestamps. To run several comparisons without recompiling, pass the same verified client folder to `tools/pilot.py --packages`.

## Source-only delivery

```sh
python tools/package.py
python tools/package.py --verify
```

A normal package build requires every distribution input to match HEAD. Files outside the distribution list such as local research are excluded. For a private rehearsal during development pass `--allow-dirty`. Choose a new output path with `--output PATH` to preserve past builds.

Each invocation gives `cargo package` a fresh target directory for its two archives. Compiled checks and examples still share the build cache. Reusing an old archive path can retain bytes from a larger file even when Cargo reports success. The source and candidate verifiers require one complete gzip member per crate. Rebuild any rejected archive from its source.

The tool checks Cargo's two package archives with a temporary local dependency override and runs the examples from a clean source ZIP. It recreates ten Rust timing summaries, two inventory pilot reports and two request batching reports from the compressed synthetic samples in that ZIP. It compares each study with its repeat and renders the [paging comparison](pilot.md#inspect-saved-evidence) with the extracted tools. It emits both crates, the ZIP and SHA256SUMS. The complete source ZIP is the simplest way to share a local build because it keeps the path dependency intact. A single crate file cannot resolve the unpublished derive dependency on crates.io.

The source ZIP uses a stable entry order, timestamp and file mode. It normalizes UTF-8 text to LF and preserves the compressed samples byte for byte. Entries use the ZIP store method so different Deflate implementations can reproduce the same ZIP from identical inputs. This adds some space for source text and avoids compressing files again. Compare source ZIP checksums separately from the two Cargo archives, which also contain Cargo-generated metadata.

## Verify the release across platforms

The [CI workflow](../.github/workflows/ci.yml) checks public branch pushes and pull requests with read-only repository access. All jobs check repository visibility before allocating runners. See [hosted checks](verification.md#hosted-checks) for the matrix and the additional checks under **Actions → CI → Run workflow**. CI keeps candidate files on each runner and publishes no artifacts.

The separate [delivery workflow](../.github/workflows/release.yml) is restricted to version tags such as `v0.3.0` in a private repository. It skips the public repository. It builds native packages on x64 Windows for CPython 3.13 and 3.14 and on x86-64 Linux for CPython 3.13. Each job installs and tests its own clients, checks the browser demo and rebuilds its native wheel from source.

The assembly job downloads [each artifact into its own directory](https://github.com/actions/download-artifact/blob/9000827ccba6bdab643e8b6fd33ac0654aef8333/README.md#download-all-artifacts). It checks the outer checksum, embedded manifest and native platform of each candidate. Every shared file, including both Rust crates, must match byte for byte across all three builds. The assembly then creates a portable ZIP using only those shared files. It preserves the three original native archives and writes one SHA256SUMS for the four downloads. The resulting private candidate is retained for seven days.

To rehearse assembly locally, put the three candidate directories from the same reviewed commit under separate names. Run the following from the checkout used to build them.

```sh
python tools/candidate.py --combine target/linux313/candidate target/windows313/candidate target/windows314/candidate --output target/downloads
```

Only a manual run against the exact version tag with `create_draft` enabled grants a separate job write access and creates a [draft release](https://cli.github.com/manual/gh_release_create). GitHub [requires the workflow on the default branch](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#workflow_dispatch) to dispatch it manually. No step publishes a release or writes to a public registry. Before distributing binaries or publishing to a registry, confirm package names, review third-party notices for the shipped dependencies, inspect all included files and document the stability policy. Use an exact reviewed commit and retain the verification logs.

Every source ZIP and candidate includes [LICENSE](../LICENSE) and [NOTICE.md](../NOTICE.md). Keep the copies beside the derive, Python, native and TypeScript manifests identical to the root files so each package can be built independently. The package checks compare the included notices with the project originals. The native software bill of materials records dependencies separately.

Keep [Cargo include patterns](https://doc.rust-lang.org/cargo/reference/manifest.html#the-exclude-and-include-fields) anchored to each crate root. A bare filename can also pick up files with the same name inside local dependencies. Inspect both file lists with `cargo package --list --locked -p custom-serializer` and `cargo package --list --locked -p custom-serializer-derive`. The package verifier also checks extracted paths against the distribution list.

See [Cargo packaging](https://doc.rust-lang.org/cargo/commands/cargo-package.html) and [GitHub workflow syntax](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax) for the underlying tools.
