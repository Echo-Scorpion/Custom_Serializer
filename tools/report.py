"""Build a standalone comparison from verified Rust and pilot study pairs."""

import argparse
import json
from fractions import Fraction
from pathlib import Path

if __package__:
    from . import bench
    from .evidence import paired_score, typical
    from .pilot_report import pilot_pairs
else:
    import bench
    from evidence import paired_score, typical
    from pilot_report import pilot_pairs

DESCRIPTIONS = {
    "approval": "Each control sends the same known positions. Load checks a prebuilt snapshot. Write encodes the delta alone. Scan and adjust include writing, reception, checking eight totals and committing. Numbers count changed rows.",
    "columns": "Rows includes gathering. Ready starts with dense arrays. JSON and Postcard receive the same source as each group. The row writer reference always starts with rows.",
    "transport": "Loopback through a byte-checking receiver. Bytes include one reply byte. Capture prepares twice the returned rows. Send reuses preparation. Packet sends complete bytes.",
    "validation": "Consume the complete valid payload. Integer-only records can be checked by width. Offsets also builds an index.",
    "pages": "Capture includes preparation. Select and replace reuse a prepared batch. Fresh and rebuild use the ordinary encoder.",
    "exclusive": "Mutate and apply edit one owner’s batch. Staged and apply start with a prepared patch. Discovery is excluded.",
    "revisions": "Compare revision messages from ordinary records and prepared inputs with the same changed positions.",
    "index": "Lookup reads one record from the indexed input. Page and serialize page return the last 16 records or fewer. Bytes show the input for lookup and the output for pages.",
    "scan": "Sum quantities from the full input. JSON projects one field. Streaming JSON avoids a vector. Postcard walks borrowed records. Columnar validates every column. Older studies only include the original JSON control.",
    "inline": "Inline strings use a fixed capacity. Keep these results separate from heap-owned and borrowed text.",
    "owned": "Read allocates owned strings. Refresh can reuse existing storage.",
    "borrow": "Decoded text borrows from the original frame. Write and reuse have different allocation costs.",
}


def values(times, key):
    return [
        *(
            float(typical(list(d[key].values())) / bench.calls(key))
            for d in (times.medians, times.highs)
        ),
        times.sizes[key],
    ]


def reference(times, key, control, *alternatives):
    # A different format can be fastest at each percentile in each process.
    # Normalize first. Round only after the paired decision.
    durations = []
    ratios = []
    for data in (times.medians, times.highs):
        best = {
            trial: min(
                Fraction(data[ref][trial], bench.calls(ref))
                for ref in (control, *alternatives)
            )
            for trial in data[key]
        }
        durations.append(float(typical(list(best.values()))))
        ratios.append(
            [
                elapsed * bench.calls(key) / data[key][trial]
                for trial, elapsed in best.items()
            ]
        )
    size = None if alternatives else times.sizes[control]
    return paired_score([*durations, size], ratios)


def format_controls(keys, key):
    yield "JSON", (*key[:3], "json")
    if (*key[:3], "postcard") in keys:
        yield "Postcard", (*key[:3], "postcard")
    if key[0] == "scan" and (*key[:3], "json_stream") in keys:
        yield "Streaming JSON", (*key[:3], "json_stream")


def controls(keys, key):
    scope, n, task, variant = key
    yield from format_controls(keys, key)
    if scope == "columns" and variant not in ("general", "columnar"):
        yield "Columnar from rows", bench.row_writer(key)
    if scope == "approval" and task.startswith("adjust_"):
        yield (
            "Full scan · same codec",
            (scope, n, task.replace("adjust_", "scan_"), variant),
        )
    if scope == "transport":
        stage, order = task.split("_", 1)
        codec = variant.removesuffix("_vectored")
        if codec != variant:
            yield "Contiguous · same codec", (*key[:3], codec)
        if stage != "packet":
            yield "Packet · same codec", (scope, n, "packet_" + order, codec)
        if stage in ("capture", "send"):
            for other, label in (
                (codec, "same codec"),
                ("json", "JSON"),
                ("postcard", "Postcard"),
            ):
                yield "Fresh · " + label, (scope, n, "fresh_" + order, other)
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


def comparisons(a, b, key):
    keys = a.sizes.keys()
    scores = {
        name: [reference(data, key, ref) for data in (a, b)]
        for name, ref in controls(keys, key)
    }
    formats = [ref for _, ref in format_controls(keys, key)]
    if len(formats) > 1:
        scores["Fastest format"] = [reference(data, key, *formats) for data in (a, b)]
    return scores


def describe(key, sweep):
    scope, n, task, variant = key
    if scope != "update":
        suffix = " · single" if task.startswith(("direct_", "vector_")) else ""
        return scope.capitalize() + suffix, DESCRIPTIONS[scope]

    prefix = "Change sweep · " if sweep else "Update · "
    if variant == "general":
        return (
            prefix + "full replacement",
            "Each format writes the entire page and refreshes an existing client.",
        )
    if variant == "capped" and bench.capped_payload(n, task) == "general":
        return (
            prefix + "adaptive fallback",
            "Discovery exceeds one eighth of the page. The sender stops and writes a full General frame. JSON and Postcard send a full page immediately.",
        )
    return (
        prefix + "delta against full",
        "JSON and Postcard replace the full page. Known deltas start with changed positions. Reuse retains displaced rows. Capped discovery stays within one eighth of the page.",
    )


def pairs(inputs):
    panels = {}
    seen = set()
    for first, second in inputs:
        left, a = bench.verified_study(first, seen=seen)
        right, b = bench.verified_study(second, seen=seen)
        bench.compare(left, right)
        keys = a.sizes.keys()
        if a.counts != b.counts:
            raise ValueError("different sample counts")
        quick = set(a.counts.values()) == {11}
        sweep = all(k[0] == "update" for k in keys)
        groups = {}
        for key in sorted(keys):
            scope, n, task, variant = key
            if variant in bench.CONTROLS:
                continue
            title, note = describe(key, sweep)
            if title in panels:
                raise ValueError("overlapping study groups")
            panel = groups.setdefault(
                title,
                dict(
                    title=title,
                    note=note,
                    runs=left[0]["runs"],
                    quick=quick,
                    rows=[],
                ),
            )
            panel["rows"].append(
                {
                    "task": task,
                    "samples": a.counts[key],
                    "n": int(n),
                    "variant": variant,
                    "values": [values(data, key) for data in (a, b)],
                    "controls": comparisons(a, b, key),
                }
            )
            if scope == "index":
                panel.update(unit="source rows", singular="source row")
                if task in ("page", "serialize_page", "lookup"):
                    panel["rows"][-1]["selected"] = (
                        1 if task == "lookup" else min(16, int(n))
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
    for flag, kind in (("--pair", "Rust"), ("--pilot-pair", "pilot")):
        p.add_argument(
            flag,
            type=Path,
            nargs=2,
            action="append",
            default=[],
            metavar=("PRIMARY", "REPEAT"),
            help=f"Compare two independent {kind} studies. May be repeated.",
        )
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    if args.output.suffix.lower() != ".html":
        p.error("choose a new .html file")
    if not args.pair and not args.pilot_pair:
        p.error("provide --pair or --pilot-pair")
    data = pairs(args.pair) if args.pair else []
    if args.pilot_pair:
        data.extend(pilot_pairs(args.pilot_pair))
    write(args.output, data)
    print(f"Wrote {sum(len(x['rows']) for x in data)} paired cases to {args.output}")


if __name__ == "__main__":
    main()
