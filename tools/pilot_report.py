"""Present checked pilot observations in the standalone paired report."""

from collections import defaultdict
from fractions import Fraction
from typing import NamedTuple

if __package__:
    from . import column_results, forward_results, pilot_results, refresh_results
    from .evidence import paired_score, typical
else:
    import column_results
    import forward_results
    import pilot_results
    import refresh_results
    from evidence import paired_score, typical

NOTES = {
    "inventory": (
        "Inventory",
        "Request through HTML, including the relay. Bytes count the payload. "
        "JSON writers trust their input. Checked JSON refers to the reader. "
        "The basic JSON readers skip per-record validation and are separate controls.",
    ),
    "batch": (
        "Paging",
        "Time through the last range. Each task names the first page size and "
        "subsequent chunk size. Bytes include all request and reply headers. "
        "JSON writers trust their input. Readers validate each range.",
    ),
    "forward": (
        "Forwarding",
        "Match the same operation and source size. Preparation, fresh encoding "
        "and prepared selections are separate tasks. JSON writers trust their input. "
        "JSON readers check the schema.",
    ),
    "columns": (
        "Column writers",
        "Rows include staging. Ready starts with packed arrays. Pure copy is excluded.",
    ),
}
REFRESH = {
    "copy": (
        "Copy rows",
        "Copy the entire approved page into independent mutable rows. No transfer or writer work. This clock is separate from both delivery totals.",
    ),
    "prepare": (
        "First load",
        "Create the receiver, check the seed and authorize it. Bytes count the seed.",
    ),
    "read": (
        "Approval",
        "Check the second delivery and commit after key and total checks.",
    ),
    "write": ("Update writer", "Encode a known change. Discovery is excluded."),
    "combined": (
        "Update",
        "Write and approve the second delivery. Initial setup is excluded.",
    ),
    "with_setup": (
        "Two deliveries",
        "Initial approval plus writing and approving the second delivery. Bytes include both packets.",
    ),
}
PAYLOAD_FIELDS = (
    "bytes",
    "wire_bytes",
    "calls",
    "changes",
    "seed_bytes",
    "seed_fingerprint",
    "fingerprint",
    "retained",
    "buffers",
    "writer_input",
)


class PathTimes(NamedTuple):
    size: int | None
    trials: list
    residual: list | None = None

    def values(self):
        medians, tails = zip(*self.trials, strict=True)
        return [float(typical(medians)), float(typical(tails)), self.size]

    def against(self, other):
        ratios = [
            [
                Fraction(base[i], current[i])
                for current, base in zip(self.trials, other.trials, strict=True)
            ]
            for i in (0, 1)
        ]
        score = paired_score(other.values(), ratios)
        if self.residual is not None:
            score["residual_ns"] = float(typical(self.residual))
            score["within_budget"] = sum(
                10 * rest <= control[0]
                for rest, control in zip(self.residual, other.trials, strict=True)
            )
        return score


def fastest(paths):
    # The winner can differ by process and percentile. A mix of different
    # packet sizes has no single honest byte count.
    sizes = {path.size for path in paths}
    return PathTimes(
        sizes.pop() if len(sizes) == 1 else None,
        [
            (min(x[0] for x in run), min(x[1] for x in run))
            for run in zip(*(path.trials for path in paths), strict=True)
        ],
    )


def workload(row):
    """Return the raw timing key and a label for the matching operation."""
    n, route = row["rows"], row["route"]
    if "initial" in row:
        first, chunk = row["initial"], row["chunk"]
        return (n, first, chunk, route), f"First {first}, then {chunk}"
    task = row["task"]
    if "changed" in row:
        count = row["changed"]
        label = task if task in ("open", "fresh") else f"{task} · {count} changed"
        return (n, task, count, route), label
    return (n, task, route), task


def role(family, route):
    if family in ("inventory", "batch"):
        if route in ("general", "portable"):
            return "candidate"
        return "basic" if route.endswith("-basic") else "control"
    if family == "columns":
        if route in ("copy", "js-copy"):
            return "diagnostic"
        controls = (*column_results.CONTROLS, *column_results.JS_CONTROLS)
        control = route.removesuffix(".checked") in controls
    elif family == "refresh":
        control = refresh_results.encoding(route) in ("json", "msgpack", "v8")
    else:
        control = forward_results.format_name(route) == "json"
    return "control" if control else "candidate"


def size(row, stage):
    if stage == "copy":
        return 0
    if stage == "prepare":
        return row["seed_bytes"]
    if stage == "with_setup":
        return row["seed_bytes"] + row["bytes"]
    return row.get("wire_bytes", row["bytes"])


def groups(folder, family, seen, info):
    timings = {}
    summary = pilot_results.verify(folder, seen=seen, timings=timings, info=info)
    required = ("version", "platform", "arch", "python", "node", "rustc")
    if info.get("profile") not in ("release", "debug") or not all(
        isinstance(info.get(k), str) and info[k].strip() for k in required
    ):
        raise ValueError("incomplete pilot runtime metadata")
    if family in ("inventory", "batch"):
        forward_results.validate_metadata(info, files=None)
    pipe = None
    by_work = defaultdict(dict)
    signatures = {}
    for row in summary:
        key, label = workload(row)
        signatures[key] = tuple(row.get(field) for field in PAYLOAD_FIELDS)
        trace = timings.pop(key)
        if row["rows"] == 0:
            pipe = float(typical([s[0] for s in trace["total"]]))
            continue
        residual = trace.pop("residual", None)
        route = row["route"]
        if role(family, route) == "diagnostic":
            continue
        runtime = (
            "" if family in ("inventory", "batch") else forward_results.runtime(route)
        )
        for stage, trials in trace.items():
            work = runtime, stage, row["rows"], label
            by_work[work][route] = PathTimes(size(row, stage), trials, residual)
    if timings:
        raise ValueError("unmatched pilot measurements")
    return signatures, by_work, pipe


def panel(family, runtime, stage, info, routes):
    name, note = REFRESH[stage] if family == "refresh" else NOTES[family]
    if family == "refresh":
        name = "Refresh · " + name
        if runtime == "py" and any(".sparse" in route for route in routes):
            note += " Routes marked .sparse share blocks of rows on larger pages. Other Python routes use flat pages."
    if runtime:
        name += " · " + ("TypeScript" if runtime == "js" else "Python")
    if family in ("columns", "refresh"):
        if any(route.endswith(".checked") for route in routes):
            note += " Controls with .checked validate the writer input. Other controls trust it."
        else:
            note += " All control writers trust their input."
        if stage in ("prepare", "read", "copy"):
            note += " These times exclude writing. All receivers check their input."
    note += (
        " Fastest chooses the lowest time per process and percentile. "
        "A dash for bytes means the eligible controls have different sizes."
    )
    design = info["design"]
    if family in ("inventory", "batch"):
        backend = "native" if design["native"] else "portable"
        note += f" General uses {backend} Python."
    quick = (
        design["runs"] < 2 or design["samples"] < 20 or info.get("profile") == "debug"
    )
    return dict(
        title=name,
        note=note,
        runs=design["runs"],
        samples=design["samples"],
        quick=quick,
        rows=[],
    )


def rows(family, work, left, right):
    if left.keys() != right.keys():
        raise ValueError("different pilot routes")
    _, _, n, label = work
    eligible = [k for k in left if role(family, k) == "control"]
    name = "Fastest checked JSON" if family == "inventory" else "Fastest matched"
    controls = {name: eligible}
    if family in ("columns", "refresh"):
        checked = [k for k in eligible if k.endswith(".checked")]
        if checked:
            controls["Checked writers"] = checked
            controls["Trusted writers"] = [k for k in eligible if k not in checked]
    for route in left:
        if role(family, route) in ("control", "basic"):
            controls[route] = [route]
    if not all(controls.values()):
        raise ValueError("missing pilot control")
    refs = {
        tag: [fastest([side[k] for k in choices]) for side in (left, right)]
        for tag, choices in controls.items()
    }
    for route in left:
        if role(family, route) != "candidate":
            continue
        paths = (left[route], right[route])
        yield dict(
            n=n,
            task=label,
            variant=route,
            values=[t.values() for t in paths],
            controls={
                tag: [t.against(ref) for t, ref in zip(paths, options, strict=True)]
                for tag, options in refs.items()
            },
        )


def pilot_pairs(inputs):
    panels = {}
    seen = set()
    for a, b in inputs:
        info, repeat = pilot_results.paired_metadata(a, b)
        family = info.get("study", "inventory").split("-")[0]
        first, left, first_pipe = groups(a, family, seen, info)
        second, right, second_pipe = groups(b, family, seen, repeat)
        if first != second or left.keys() != right.keys():
            raise ValueError("different pilot workloads or payloads")
        # The smallest pages can omit a storage variant present in the
        # rest of the same panel.
        routes = defaultdict(set)
        for (runtime, stage, _, _), paths in left.items():
            routes[runtime, stage].update(paths)
        built = {}
        for work, paths in left.items():
            runtime, stage, _, _ = work
            name = runtime, stage
            if name not in built:
                built[name] = panel(family, runtime, stage, info, routes[name])
                if family == "inventory":
                    built[name]["pipe_ns"] = [first_pipe, second_pipe]
            built[name]["rows"].extend(rows(family, work, paths, right[work]))
        for entry in built.values():
            if entry["title"] in panels:
                raise ValueError("overlapping pilot study groups")
            panels[entry["title"]] = entry
    if not panels or any(not p["rows"] for p in panels.values()):
        raise ValueError("missing pilot study")
    return list(panels.values())
