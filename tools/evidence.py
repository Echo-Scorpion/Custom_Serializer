"""Detect reused measurements after parsing and checking their dimensions."""

import hashlib


def record_run(seen, series):
    """Reject a duplicate process even if its order or archive metadata changed."""
    digest = hashlib.sha256()
    for case, samples in sorted(series):
        # The verifier already parsed labels and integers. Retain every sample
        # (including equal timings), ignoring the order in which they ran.
        digest.update(repr((case, sorted(samples))).encode("ascii"))
    key = digest.digest()
    if key in seen:
        raise ValueError("same samples cannot count twice")
    seen.add(key)
