# Security and correctness

Use private reporting through the repository owner for a suspected issue. Do not include real customer data, secrets or executable attachments. Give the affected version or commit, enabled layouts, smallest synthetic example, expected outcome and observed outcome.

## Trust model

Treat received bytes as untrusted. Set application-specific limits and authenticate the sender and stream independently. Validate authority, record freshness and business rules before applying any decoded value. A successful decode establishes structural validity and the constraints implemented by the chosen adapters. It cannot establish that values are authorized or correct.

The Rust workspace forbids unsafe code. The derive macro and custom `Wire`, `Record` and `Adapter` implementations are trusted application code. Their own allocations, conversions and panics are outside frame resource limits. A column view checks the wire representation. It does not execute application-specific adapters or enforce cross-field invariants.

A snapshot stream is scoped to its ordered selection, user and authorization context. Create a new stream on membership, ordering or authority changes. Revision checks cannot detect tampering or a producer that omits a change.

Keep public publishing disabled during development. Review changes to dependency locks, workflow permissions, release inputs, layout identifiers and golden vectors with particular care. Never work around antivirus detection to run a benchmark.
