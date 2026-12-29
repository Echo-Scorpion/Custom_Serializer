"""Paired Python and TypeScript producer costs for rows and already packed columns."""

from collections import defaultdict
from fractions import Fraction
from functools import partial

if __package__:
    from . import forward_results
    from .evidence import (
        check_design,
        compare_writers,
        record_run,
        typical,
        writer_scores,
    )
else:
    import forward_results
    from evidence import (
        check_design,
        compare_writers,
        record_run,
        typical,
        writer_scores,
    )

HEADER = "run rows task route sample bytes fingerprint buffers ns".split()
JSON = ("json", "orjson", "msgspec")
CONTROLS = (*JSON, "msgpack")
JS_CONTROLS = ("js-json", "js-v8")
JS_ROUTES = {
    "rows": [*JS_CONTROLS, "js-general", "js-compact", "js-columnar", "js-packed"],
    "ready": [*JS_CONTROLS, "js-copy", "js-packed"],
}
scenarios = forward_results.scenarios
runtime = forward_results.runtime


def routes(native, fast):
    controls = list(CONTROLS) if fast else ["json"]
    rows = [*controls, "py-general", "py-compact", "py-columnar", "py-packed"]
    ready = [*controls, "copy", "py-packed"]
    if native:
        rows.extend(["native-general", "native-compact", "native-packed"])
        ready.append("native-packed")
    return dict(rows=rows, ready=ready)


def checked_routes(paths):
    return {
        task: [
            *names,
            *(c + ".checked" for c in names if c in (*CONTROLS, *JS_CONTROLS)),
        ]
        for task, names in paths.items()
    }


def checked_python_routes(native, fast):
    return checked_routes(routes(native, fast))


def cases(native, fast, *, include_js=False, checked=False):
    paths = routes(native, fast)
    if include_js:
        for key, names in JS_ROUTES.items():
            paths[key].extend(names)
    if checked:
        paths = checked_routes(paths)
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


def client_inputs(packages):
    files = inputs(packages)
    files.extend(
        ["columns.mjs", "key.ts", "stock.ts", "sampling.mjs", "column-rows.json"]
    )
    if not packages:
        files.append("index.ts")
    return files


def checked_inputs(packages):
    return [
        *client_inputs(packages),
        "json_rows.py",
        "json.mjs",
        "protocol.mjs",
        "writer_checks.py",
        "writer_checks.mjs",
    ]


def identity(n, task, route):
    route = route.removesuffix(".checked")
    shape = task.split(".")[0]
    if route in (*JSON, "js-json"):
        return n, task, "json"
    if route in ("msgpack", "js-v8"):
        return n, task, route
    kind = route.split("-")[-1]
    return n, shape, kind if kind in ("general", "compact") else "columnar"


def summarize(
    rows,
    *,
    runs,
    samples,
    native,
    fast,
    seen=None,
    include_js=False,
    checked=False,
    timings=None,
):
    check_design(runs, samples, native, fast)
    expected = list(cases(native, fast, include_js=include_js, checked=checked))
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
        processes = defaultdict(list)
        for case in expected:
            times = sorted(series[run, case].values())
            if len(times) != samples:
                raise ValueError("incomplete column study")
            if case[-1] not in ("copy", "js-copy"):
                processes[runtime(case[-1])].append((case, times))
            stats[run, *case] = typical(times), times[(95 * samples - 1) // 100]
        for process in processes.values():
            record_run(used, process)

    def describe(n, task, route):
        shape, source = task.split(".")
        js = runtime(route) == "js"
        controls = JS_CONTROLS if js else CONTROLS if fast else ("json",)
        json_controls = ("js-json",) if js else JSON if fast else ("json",)
        ordinary = "js-columnar" if js else "py-columnar"
        times = [stats[i, n, task, route] for i in trials]
        if timings is not None:
            timings[n, task, route] = {"total": times}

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
        copy = route in ("copy", "js-copy")
        is_writer = route.removesuffix(".checked") not in controls and not copy
        packed = route.endswith("-packed")
        result = dict(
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
            vs_best_json=fmt(typical(ratios(json_controls, 0))),
            p95_vs_best_json=fmt(typical(ratios(json_controls, 1))),
            vs_msgpack=fmt(typical(ratios(["msgpack"], 0))) if fast and not js else "",
            p95_vs_msgpack=fmt(typical(ratios(["msgpack"], 1)))
            if fast and not js
            else "",
            vs_columnar_rows=fmt(typical(ratios([ordinary], 0, row_key)))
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

        if checked:
            result["writer_input"] = (
                "copy" if copy else "trusted" if route in controls else "checked"
            )
            writer_scores(
                result,
                lambda names, k: typical(ratios(names, k)),
                controls,
                score=is_writer,
            )
        if include_js:
            result["vs_v8"] = fmt(typical(ratios(["js-v8"], 0))) if js else ""
            result["p95_vs_v8"] = fmt(typical(ratios(["js-v8"], 1))) if js else ""
        return result

    return [describe(*case) for case in expected]


def summarize_clients(rows, *, runs, samples, native, fast, seen=None, timings=None):
    return summarize(
        rows,
        runs=runs,
        samples=samples,
        native=native,
        fast=fast,
        seen=seen,
        include_js=True,
        timings=timings,
    )


summarize_checked = partial(summarize, include_js=True, checked=True)


def compare(left, right):
    pairs = list(zip(left, right, strict=True))
    for a, b in pairs:
        if any(
            a[k] != b[k]
            for k in ("rows", "task", "route", "bytes", "fingerprint", "buffers")
        ):
            raise ValueError("column workloads differ")
    for host, label in (("py", "Python"), ("js", "TypeScript")):
        for group in ("rows", "ready"):
            writers = [
                pair
                for pair in pairs
                if runtime(pair[0]["route"]) == host
                and pair[0]["task"].endswith("." + group)
                and pair[0]["median_ge10"] != ""
            ]
            if not writers:
                continue
            compare_writers(f"{label} {group}", writers)
