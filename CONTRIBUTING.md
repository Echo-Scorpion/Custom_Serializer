# Contributing to Custom Serializer

Please follow the [code of conduct](CODE_OF_CONDUCT.md). Start with [GitHub Issues](https://github.com/Echo-Scorpion/Custom_Serializer/issues). Search for an existing report or specification, then use the compatibility or performance form when it fits. For a suspected security problem, follow [private reporting](SECURITY.md).

## Show the behavior

A small case that another person can run is especially helpful. Include the commit or version, operating system, toolchains, enabled features, record and field IDs, layout, relevant limits, command, expected result and observed result. State where the inputs came from and whether they are fictional, de-identified or real. Use the smallest shareable fixture. Use synthetic records for new test fixtures.

For example, [the schema upgrade test](tests/versions.rs) keeps a field's ID while changing its name and adding an omittable field. Run it from the repository root.

```sh
cargo test --locked --all-features --test versions only_explicit_upgrades_can_append_omittable_fields
```

Strict decoding rejects the different schema. An explicit compatible read preserves the original values, including zero, and reports the new field as missing. The test also checks that reading a newer record as the older type cannot silently drop the new field.

## Make a focused change

- Read the [glossary](GLOSSARY.md), [format](docs/format.md) and relevant [design decisions](https://github.com/Echo-Scorpion/Custom_Serializer/tree/main/docs/adr). Keep application-specific semantics in adapters.
- Exercise a public interface. For a wire change, compare with the independent readers and [versioned fixtures](https://github.com/Echo-Scorpion/Custom_Serializer/blob/main/vectors/v1.txt). Record a design decision before changing a published identifier or its meaning. Explain any descriptor change before updating expected bytes.
- For timing claims, compare equivalent output, validation, allocation, ownership and reuse. Report the workload, toolchain, build profile, frame sizes, sample count, median and p95. Keep raw samples outside source control unless deliberately publishing a reviewed study. See [measurement guidance](docs/performance.md).
- Keep the core independent of databases and frontends. Explain changes in code size, allocation, portability or latency. Prefer opt-in dependencies for optional features.
- Link the issue and describe the change, its trade-offs and the checks you ran. Identify any checks you could not run.

## Run the relevant checks

For the Rust workspace, use Rust 1.85 or later. The full local checks also need rustfmt, Clippy, Python 3.11 or later, Node 24 and npm. The [build guide](docs/development.md) lists the lint toolchain and optional packaging requirements.

```sh
cargo test --locked --workspace --all-features
npm ci --ignore-scripts --no-audit --no-fund --prefix bindings/typescript
python tools/check.py --typecheck
```

For wire or client changes, add `--stress` to the final command. For the installed clients, native extension or browser demo, use the matching [distribution checks](docs/development.md#complete-distribution). The [verification plan](docs/verification.md) explains the scope of each test.

## Share only what the example needs

Contribute material you have the right to share under the [project license](LICENSE). Retain applicable third-party notices. Exclude operational records, credentials, personal contact details, account information, private studies, unrelated desktop content, browser profiles and build output. Review logs and images before posting. If a screenshot helps, crop it to the relevant view, remove metadata, add descriptive alt text and include text steps to reproduce the result.
