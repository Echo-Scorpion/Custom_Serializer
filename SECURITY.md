# Security and correctness

## Report a concern privately

Use GitHub's [private vulnerability report form](https://github.com/Echo-Scorpion/Custom_Serializer/security/advisories/new) or choose **Report a vulnerability** under [Security advisories](https://github.com/Echo-Scorpion/Custom_Serializer/security/advisories). If reporting is unavailable, use [Issues](https://github.com/Echo-Scorpion/Custom_Serializer/issues) only to request a private channel. Keep technical details, reproductions and attachments out of public issues and pull requests.

In the private report, give the affected version or commit, language and runtime, features, layout, configured limits, expected behavior, observed behavior and potential impact. A minimal fictional example is useful. Leave out credentials, real customer records, personal information, private paths and executable attachments.

## What a successful read establishes

The decoder checks the wire structure and the constraints of the selected reader. The application must authenticate the sender, authorize the selection, set appropriate limits and check business rules before accepting the result. Use a trusted schema or [reviewed template](https://github.com/Echo-Scorpion/Custom_Serializer/blob/main/docs/adr/0004-share-a-trusted-empty-frame.md).

- **Rows and columns.** A Fixed index validates individual records on access. Check every result or use eager decoding before accepting the whole batch. General and Compact indexes validate the full batch before retaining row boundaries. A column view checks wire values. Application-specific adapters and cross-field rules still need their own checks.
- **Snapshots.** Bind a stream to one ordered selection and authorization scope. Start a new stream when that scope, order or membership changes. Check the base revision before applying a delta. A missed change calls for a fresh, authorized snapshot. Revision checks alone cannot prove an update is authentic or complete.
- **External storage.** Bind each row directory to the exact immutable source that was checked. Confirm access, object identity, revision and content on each read, including empty and repeated reads. See [the storage contract](https://github.com/Echo-Scorpion/Custom_Serializer/blob/main/docs/adr/0008-bind-row-ranges-to-an-immutable-source.md).
- **Application code.** Treat the derive macro, custom `Record`, `Wire` and `Adapter` implementations as trusted code. Frame limits do not bound their own allocations or prevent their panics. When an earlier page must survive a failed decode, decode into separate storage and swap only on success.

See the [format](docs/format.md), [adoption guide](docs/adoption.md) and [verification plan](docs/verification.md) for details.

## Review changes

The Rust workspace forbids unsafe code. Keep registry publication disabled for the source preview. Review changes to dependency locks, workflow permissions, release inputs, layout identifiers and golden vectors with particular care. Never work around antivirus detection to run a benchmark.
