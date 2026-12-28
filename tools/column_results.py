"""Paired Python producer costs for rows and already packed columns."""

from collections import defaultdict
from fractions import Fraction

if __package__:
    from . import forward_results
    from .evidence import check_design, record_run, typical
else:
    import forward_results
    from evidence import check_design, record_run, typical

HEADER = "run rows task route sample bytes fingerprint buffers ns".split()
JSON = ("json", "orjson", "msgspec")
CONTROLS = (*JSON, "msgpack")
scenarios = forward_results.scenarios


def routes(native, fast):
    controls = list(CONTROLS) if fast else ["json"]
    rows = [*controls, "py-general", "py-compact", "py-columnar", "py-packed"]
    ready = [*controls, "copy", "py-packed"]
    if native:
        rows.extend(["native-general", "native-compact", "native-packed"])
        ready.append("native-packed")
    return dict(rows=rows, ready=ready)


def cases(native, fast):
    paths = routes(native, fast)
    for shape, n in scenarios():
        for source, names in paths.items():
            for name in names:
                yield n, shape + "." + source, name


def inputs(packages):
    names = [
        "columns.py",
        "producer.py",
        "pilot_protocol.py",
        "stock.py",
        "key.py",
        "plan.json",
    ]
    if not packages:
        names.append("custom_serializer.py")
    return names


def identity(n, task, route):
    shape = task.split(".")[0]
    if route in CONTROLS:
        return n, task, "json" if route in JSON else route
    kind = route.split("-")[-1]
    return n, shape, kind if kind in ("general", "compact") else "columnar"


def summarize(rows, *, runs, samples, native, fast, seen=None):
    check_design(runs, samples, native, fast)
    expected = list(cases(native, fast))
    names = set(expected)
    series = defaultdict(dict)
    payloads = {}
    buffers = {}
    for run, n, task, route, sample, size, fingerprint, packed, ns in rows:
        case = n, task, route
        if (
            case not in names
            or not 1 <= run <= runs
            or not 0 <= sample < samples
            or not 0 < size <= 64 << 20
            or not 0 <= fingerprint < 1 << 64
            or not 0 < packed <= 64 << 20
            or not 0 < ns < 1 << 63
        ):
            raise ValueError("invalid column sample")
        shape = task.split(".")[0]
        if buffers.setdefault((n, shape), packed) != packed:
            raise ValueError("inconsistent input buffer size")
        wire = identity(*case)
        if payloads.setdefault(wire, (size, fingerprint)) != (size, fingerprint):
            raise ValueError("inconsistent column payload")
        # Directory, header and descriptors replace the initial u32 of
        # every variable-width offsets buffer. Required fields have no tags.
        if wire[-1] == "columnar":
            fields, text = (1, 1) if shape == "key" else (13, 5)
            if size != packed + 24 + 12 * fields + 4 * (fields + 1 - text):
                raise ValueError("column byte accounting")
        values = series[run, case]
        if sample in values:
            raise ValueError("duplicate column sample")
        values[sample] = ns

    trials = range(1, runs + 1)
    used = set() if seen is None else seen
    stats = {}
    for run in trials:
        process = []
        for case in expected:
            times = sorted(series[run, case].values())
            if len(times) != samples:
                raise ValueError("incomplete column study")
            process.append((case, times))
            stats[run, *case] = typical(times), times[(95 * samples - 1) // 100]
        record_run(used, process)

    def describe(n, task, route):
        shape, source = task.split(".")
        controls = CONTROLS if fast else ("json",)
        times = [stats[i, n, task, route] for i in trials]

        def ratios(names, part, operation=task):
            return [
                Fraction(min(stats[i, n, operation, c][part] for c in names)) / t[part]
                for i, t in zip(trials, times, strict=True)
            ]

        def fmt(value):
            return f"{float(value):.4f}"

        size, fingerprint = payloads[identity(n, task, route)]
        checks = [ratios(controls, k) for k in (0, 1)]
        median, tail = map(typical, checks)
        row_key = shape + ".rows"
        is_writer = route not in (*CONTROLS, "copy")
        packed = route.endswith("-packed")
        return dict(
            rows=n,
            task=task,
            route=route,
            bytes=size,
            fingerprint=f"{fingerprint:016x}",
            buffers=buffers[n, shape],
            median_us=fmt(typical([t[0] for t in times]) / 1000),
            p95_us=fmt(typical([t[1] for t in times]) / 1000),
            vs_best=fmt(median),
            p95_vs_best=fmt(tail),
            vs_best_json=fmt(typical(ratios(JSON if fast else ("json",), 0))),
            p95_vs_best_json=fmt(typical(ratios(JSON if fast else ("json",), 1))),
            vs_msgpack=fmt(typical(ratios(["msgpack"], 0))) if fast else "",
            p95_vs_msgpack=fmt(typical(ratios(["msgpack"], 1))) if fast else "",
            vs_columnar_rows=fmt(typical(ratios(["py-columnar"], 0, row_key)))
            if packed
            else "",
            vs_staged=fmt(typical(ratios([route], 0, row_key)))
            if packed and source == "ready"
            else "",
            median_ge10=int(median >= 10) if is_writer else "",
            p95_ge10=int(tail >= 10) if is_writer else "",
            runs_ge10=sum(x >= 10 for x in checks[0]) if is_writer else "",
            tails_ge10=sum(x >= 10 for x in checks[1]) if is_writer else "",
        )

    return [describe(*case) for case in expected]


def compare(left, right):
    pairs = list(zip(left, right, strict=True))
    for a, b in pairs:
        if any(
            a[k] != b[k]
            for k in ("rows", "task", "route", "bytes", "fingerprint", "buffers")
        ):
            raise ValueError("column workloads differ")
    for group in ("rows", "ready"):
        writers = [
            pair
            for pair in pairs
            if pair[0]["task"].endswith("." + group) and pair[0]["median_ge10"] != ""
        ]
        med = sum(all(r["median_ge10"] for r in pair) for pair in writers)
        both = sum(
            all(r["median_ge10"] and r["p95_ge10"] for r in pair) for pair in writers
        )
        print(
            f"Python {group} vs fastest matched control, {med}/{len(writers)} medians and {both}/{len(writers)} including p95"
        )
