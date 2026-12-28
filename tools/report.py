"""Build a standalone comparison from two or more verified Rust studies."""

import argparse
import json
from fractions import Fraction
from pathlib import Path

if __package__:
    from . import bench
    from .evidence import typical
else:
    import bench
    from evidence import typical

EXCLUDED = {"clone_rows", "copy_frame", "decoded", "json", "postcard"}
DESCRIPTIONS = {
    "validation": "Consume the complete valid payload. Integer-only records can be checked by width. Offsets also builds an index.",
    "pages": "Capture includes preparation. Select and replace reuse a prepared batch. Fresh and rebuild use the ordinary encoder.",
    "exclusive": "Mutate and apply edit one owner’s batch. Staged and apply start with a prepared patch. Discovery is excluded.",
    "revisions": "Compare revision messages from ordinary records and prepared inputs with the same changed positions.",
    "index": "Lookup and page reuse the index. Build includes the initial scan. The retained vector lookup is a separate memory tradeoff.",
    "update": "JSON and Postcard send full replacements. Known deltas begin with a list of changed positions.",
    "scan": "Aggregate quantities without materializing all rows. This test has no Postcard control.",
    "inline": "Inline strings use a fixed capacity. Keep these results separate from heap-owned and borrowed text.",
    "owned": "Read allocates owned strings. Refresh can reuse existing storage.",
    "borrow": "Decoded text borrows from the original frame. Write and reuse have different allocation costs.",
}


def values(times, key):
    sizes, medians, highs = times
    return [
        *(
            float(typical(list(d[key].values())) / bench.calls(key))
            for d in (medians, highs)
        ),
        sizes[key],
    ]


def reference(times, key, control):
    _, medians, highs = times
    # Divide within each process before combining runs. Never take the
    # ratio of two independently rounded summaries to determine a pass.
    ratios = [
        [
            Fraction(total * bench.calls(key), data[key][trial] * bench.calls(control))
            for trial, total in data[control].items()
        ]
        for data in (medians, highs)
    ]
    gains = [typical(samples) for samples in ratios]
    return {
        "values": values(times, control),
        "gain": list(map(float, gains)),
        "pass": [x >= 10 for x in gains],
        "runs": [sum(x >= 10 for x in result) for result in ratios],
    }


def controls(keys, key):
    scope, n, task, variant = key
    yield "JSON", (*key[:3], "json")
    if (*key[:3], "postcard") in keys:
        yield "Postcard", (*key[:3], "postcard")
    if scope == "validation" and variant != "general":
        yield "Typed General", (*key[:3], "general")
    if scope in ("pages", "revisions", "exclusive"):
        fresh = bench.fresh_page(task)
        if fresh != task:
            label = "Immutable" if scope == "exclusive" else "Fresh"
            yield label + " · same codec", (scope, n, fresh, variant)
            for fmt, name in (("json", "JSON"), ("postcard", "Postcard")):
                yield label + " · " + name, (scope, n, fresh, fmt)
    if task.startswith("direct_"):
        yield (
            "Vector · same codec",
            (scope, n, task.replace("direct_", "vector_"), variant),
        )


def pairs(inputs):
    panels = {}
    seen = set()
    for first, second in inputs:
        left, a = bench.verified_study(first, seen=seen)
        right, b = bench.verified_study(second, seen=seen)
        bench.compare(left, right)
        keys = a[0].keys()
        sweep = all(k[0] == "update" for k in keys)
        groups = {}
        for key in sorted(keys):
            scope, n, task, variant = key
            if variant in EXCLUDED:
                continue
            title = scope.capitalize()
            if task.startswith(("direct_", "vector_")):
                title += " · single"
            if sweep:
                title += " · change sweep"
            if title in panels:
                raise ValueError("overlapping study groups")
            panel = groups.setdefault(
                title,
                dict(
                    title=title, note=DESCRIPTIONS[scope], runs=left[0]["runs"], rows=[]
                ),
            )
            panel["rows"].append(
                {
                    "task": task,
                    "n": int(n),
                    "variant": variant,
                    "values": [values(data, key) for data in (a, b)],
                    "controls": {
                        name: [reference(data, key, ref) for data in (a, b)]
                        for name, ref in controls(keys, key)
                    },
                }
            )
        panels.update(groups)
    if not panels:
        raise ValueError("at least one pair is required")
    return list(panels.values())


def write(output, panels):
    text = Path(__file__).with_suffix(".html").read_text(encoding="utf8")
    data = json.dumps(panels, ensure_ascii=True, allow_nan=False, separators=(",", ":"))
    token = "<!--PAIRED_RESULTS-->"
    if text.count(token) != 1:
        raise ValueError("invalid report template")
    body = text.replace(token, data.replace("<", r"\u003c"))
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("x", encoding="utf8", newline="\n") as stream:
        stream.write(body)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument(
        "--pair",
        type=Path,
        nargs=2,
        action="append",
        required=True,
        metavar=("PRIMARY", "REPEAT"),
    )
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    if args.output.suffix.lower() != ".html":
        p.error("choose a new .html file")
    data = pairs(args.pair)
    write(args.output, data)
    print(f"Wrote {sum(len(x['rows']) for x in data)} paired cases to {args.output}")


if __name__ == "__main__":
    main()
