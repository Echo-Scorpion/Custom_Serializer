# Keep checked row boundaries with an immutable storage binding

[ADR 0007](0007-index-checked-variable-rows.md) requires checking the full General or Compact frame before trusting its boundaries. A relay that already has a verified range store can release the payload after that check. Its in-memory directory owns a copy of the schema header, row ends, limits and the host's binding to that exact frame. There is no new wire layout, persistent index parser or storage dependency.

For each page the library validates the row range and output size, then asks for exactly one payload span. The host checks permission, object identity, revision and content even on repeated and empty reads. A length check alone cannot detect a same-length substitution. The output goes through ordinary frame validation before use. Changing a source requires a fresh directory.

A directory saves buffer space at the cost of a storage read and page assembly. Prefer keeping the prepared batch when memory permits and access is frequent. Arbitrary projections and disjoint positions remain available through a resident selection.
