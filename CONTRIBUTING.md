# Contributing

Start with the [glossary](GLOSSARY.md), [format](docs/format.md) and [development guide](docs/development.md). Track shared work in the project's private GitHub Issues. Describe the caller, expected values, malformed input behavior and what will be measured.

1. Exercise a public interface with a small independent example. Keep fixture data synthetic.
2. Keep the general module independent of any ERP, database or frontend. Put application-specific semantics in a field adapter.
3. For an encoding change, show wire compatibility with independent readers and versioned fixtures. Record a new design decision before changing a published identifier or its meaning.
4. Run the local checks. Include raw results and a comparable baseline for performance changes. Keep raw samples outside source control unless deliberately publishing a reviewed study.
5. Explain the trade-off in code size, allocation, portability and latency. Avoid adding a dependency to the core for work a caller can opt into.

Do not commit operational records, credentials, generated build outputs or browser profiles. The private development phase has no public contributor license agreement or public release.
