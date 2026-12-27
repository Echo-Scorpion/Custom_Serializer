# Validate variable-width frames before returning a row index

Unlike a Fixed slot, a variable-length row has no independent address. A corrupted earlier length could shift every later boundary. General and Compact therefore validate the complete batch with the ordinary typed reader while recording row ends. The caller opts into a second read of each requested row in exchange for retaining four bytes per row. A range copy can reuse those checked boundaries without invoking converters again.

The Fixed contract in [ADR 0005](0005-validate-fixed-rows-on-access.md) is unchanged. Its slot addresses depend only on the checked schema and frame length.
