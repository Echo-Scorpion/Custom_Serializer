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


def paired_score(values, ratios):
    """Judge exact process ratios before converting the display values to floats."""
    gains = [typical(samples) for samples in ratios]
    return {
        "values": values,
        "gain": list(map(float, gains)),
        "pass": [x >= 10 for x in gains],
        "runs": [sum(x >= 10 for x in result) for result in ratios],
    }


def writer_scores(result, ratio, controls, *, prefix="", score=True):
    """Keep trusted-source timing. Score validation and the fastest of either too."""
    checked = [c + ".checked" for c in controls]
    for key, names in (("checked", checked), ("fastest", [*controls, *checked])):
        median, tail = (ratio(names, k) for k in (0, 1))
        result[prefix + "vs_" + key] = f"{float(median):.4f}"
        result[prefix + "p95_vs_" + key] = f"{float(tail):.4f}"
        result[prefix + key + "_median_ge10"] = int(median >= 10) if score else ""
        result[prefix + key + "_p95_ge10"] = int(tail >= 10) if score else ""


def compare_writers(label, pairs, prefix=""):
    """A hit must survive both studies. Test thresholds before rounding."""
    choices = [("", "trusted source")]
    if prefix + "checked_median_ge10" in pairs[0][0]:
        choices.extend(
            (("checked_", "checked source"), ("fastest_", "fastest of both"))
        )
    scores = []
    for mode, name in choices:
        med = prefix + mode + "median_ge10"
        tail = prefix + mode + "p95_ge10"
        count = sum(all(r[med] for r in pair) for pair in pairs)
        both = sum(all(r[med] and r[tail] for r in pair) for pair in pairs)
        scores.append(
            f"{name} {count}/{len(pairs)} median and {both}/{len(pairs)} including p95"
        )
    print(label + " vs " + ", ".join(scores))
