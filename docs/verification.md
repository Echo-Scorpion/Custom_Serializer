# Verification plan

[Project scope](https://github.com/Echo-Scorpion/Custom_Serializer/issues/1) covers the public interfaces below. Each test exercises an observable result using synthetic data.

| Interface | Detects | Outside its scope |
| --- | --- | --- |
| Record definition and derive | Invalid declarations, loss of field identity or meaning | Producer business rules |
| Typed encode and decode | Wrong values, malformed input, impossible payload lengths, excess allocation requests, incompatible schemas | Authorization and transport |
| Frame inspection and borrowed reads | Wrong offsets, lifetime, fixed lookup or selective access behavior | Application ownership policy |
| Snapshot and delta | Stale, corrupt or misdirected updates, partial application, storage reuse across changes | Upstream change tracking |
| Layout choice | Unsupported formats and loss of required constraints | Predicting time on a new machine |
| Portable vectors | Byte differences or conflicting accept and reject decisions across implementations | Full client integration |
| Clean consumer builds and packaging | Missing dependencies, feature interactions, incomplete archives | Registry ownership |

Performance comparisons use the same source values, destination ownership and validation. Report payload size alongside time. An improvement in one stage does not establish a gain for a complete application.

## Independent readers

The Rust example checks typed records against the frozen frames. Each reference implementation also constructs the original records independently, tests all truncation points and rejects damaged delta bases. A shared corpus flips the high and low bit of each byte separately, cuts frames at every position and appends surplus bytes. Rust, Python and TypeScript each report an independent decision for every case. A valid change must re-encode to exactly the same bytes. Use `python tools/interop.py --typecheck` to reproduce the comparison.

## Releasing

The standard benchmark and the change-budget sweep each have their own pair of sample archives. The summary verifier checks case coverage, sample counts, consistent message sizes across equivalent delta strategies and the full-page fallback above the cutoff. Both comparisons run against the files unpacked from the release candidate.

The CI Rust matrix exercises the minimum toolchain and current stable on Linux, plus stable on Windows. The quality job uses the formatting and Clippy toolchain in the [development guide](development.md). Use `python tools/check.py --matrix-only` to reproduce the feature checks. A release candidate also runs a short optimized benchmark to verify the executable and sample collection. Timing on shared hosted runners is advisory. The portable job tests the packaging and reporting tools using `python -B -m unittest tools.test_tools`. The package rehearsal recomputes the saved measurement tables after unpacking the source.
