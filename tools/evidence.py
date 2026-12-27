"""Detect reused measurements after parsing and checking their dimensions."""

import hashlib
from fractions import Fraction
from statistics import median


def typical(values):
    """Retain exact values even when averaging the two middle observations."""
    if len(values) % 2:
        return Fraction(median(values))
    return median([Fraction(n) for n in values])


def check_design(runs, samples, native, fast):
    if (
        type(runs) is not int
        or not 1 <= runs <= 20
        or type(samples) is not int
        or not 1 <= samples <= 1001
    ):
        raise ValueError("invalid sample dimensions")
    if type(native) is not bool or type(fast) is not bool:
        raise ValueError("invalid selection")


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
