"""Compare checked row operations in each runtime, with and without reuse."""

import re
from collections import defaultdict
from fractions import Fraction
from math import ceil

if __package__:
    from .evidence import check_design, record_run, typical
else:
    from evidence import check_design, record_run, typical


HEADER = "run rows task route sample bytes fingerprint retained ns".split()
PAIRS = {"window": "fresh_window", "scatter": "fresh_scatter"}


def inputs(packages):
    names = [
        "forward.py",
        "forward.mjs",
        "json_rows.py",
        "sampling.mjs",
        "producer.py",
        "json.mjs",
        "stock.py",
        "stock.ts",
        "key.py",
        "key.ts",
        "fixture.json",
        "plan.json",
    ]
    if not packages:
        names.extend(("custom_serializer.py", "index.ts"))
    return names


def validate_metadata(info, *, files=inputs):
    def digest(value):
        return isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value)

    packages = info.get("packages")
    checks = info.get("inputs")
    extra = info.get("extra")
    if (
        type(packages) is not bool
        or (not packages and info["design"]["native"])
        or (
            not digest(info.get("clients"))
            if packages
            else info.get("clients") is not None
        )
        or (
            files is not None
            and (
                not isinstance(checks, dict)
                or checks.keys() != set(files(packages))
                or not all(map(digest, checks.values()))
            )
        )
        or not isinstance(extra, dict)
        or extra.keys() != ({"orjson", "msgspec"} if info["design"]["fast"] else set())
        or not all(isinstance(v, str) and v for v in extra.values())
        or info.get("warmups") != 4
    ):
        raise ValueError("incomplete producer metadata")


def scenarios():
    return [(shape, n) for shape in ("key", "stock") for n in (1, 16, 200, 500, 2048)]


def tasks(shape):
    both = (
        "encode",
        "decode",
        "validate",
        "prepare",
        "capture",
        "fresh_window",
        "window",
        "fresh_scatter",
        "scatter",
    )
    return both + (("refresh_one", "refresh_all") if shape == "stock" else ())


def routes(native, fast):
    choices = [
        "py-json",
        "py-general",
        "py-compact",
        "js-json",
        "js-general",
        "js-compact",
    ]
    if native:
        choices.extend(("native-general", "native-compact"))
    if fast:
        choices.extend(("py-orjson", "py-msgspec"))
    return choices


def runtime(route):
    return "js" if route.startswith("js-") else "py"


def format_name(route):
    codec = route.split("-")[1]
    return codec if codec in ("general", "compact") else "json"


def content_key(n, task, route):
    # Check the same complete payload within and across both languages.
    shape, operation = task.split(".")
    if operation in ("decode", "validate", "prepare", "capture"):
        operation = "encode"
    elif operation in PAIRS:
        operation = PAIRS[operation]
    return shape, n, operation, format_name(route)


def summarize(rows, *, runs, samples, native, fast, seen=None, timings=None):
    check_design(runs, samples, native, fast)
    choices = routes(native, fast)
    expected = [
        (n, f"{shape}.{task}", route)
        for shape, n in scenarios()
        for task in tasks(shape)
        for route in choices
    ]
    names, sizes, retained = set(expected), {}, {}
    series = defaultdict(dict)
    for run, n, task, route, sample, size, fingerprint, kept, ns in rows:
        case = n, task, route
        if (
            case not in names
            or not 1 <= run <= runs
            or not 0 <= sample < samples
            or not 0 < size <= 64 << 20
            or not 0 <= fingerprint < 1 << 64
            or not 0 < ns < 1 << 63
        ):
            raise ValueError("invalid forwarding sample")
        buf = task.endswith((".prepare", ".capture"))
        if not (size + 4 * n <= kept <= 256 << 20 if buf else kept == 0):
            raise ValueError("invalid retained buffer size")
        if retained.setdefault(case, kept) != kept:
            raise ValueError("retained capacity changed")
        payload = size, fingerprint
        if sizes.setdefault(content_key(*case), payload) != payload:
            raise ValueError("inconsistent payload")
        values = series[run, case]
        if sample in values:
            raise ValueError("duplicate sample")
        values[sample] = ns

    used = set() if seen is None else seen
    stats = {}
    for run in range(1, runs + 1):
        processes = {"py": [], "js": []}
        for case in expected:
            observations = sorted(series[run, case].values())
            if len(observations) != samples:
                raise ValueError("incomplete forwarding study")
            processes[runtime(case[-1])].append((case, observations))
            stats[run, *case] = (
                typical(observations),
                observations[(95 * samples - 1) // 100],
            )
        for process in processes.values():
            record_run(used, process)

    def describe(n, task, route):
        host = runtime(route)
        controls = [
            c for c in choices if runtime(c) == host and format_name(c) == "json"
        ]
        shape, operation = task.split(".")
        trials = range(1, runs + 1)
        times = [stats[i, n, task, route] for i in trials]
        if timings is not None:
            timings[n, task, route] = {"total": times}

        def ratio(control, column):
            return typical(
                [
                    Fraction(min(stats[i, n, task, c][column] for c in control))
                    / times[i - 1][column]
                    for i in trials
                ]
            )

        def fmt(value):
            return f"{float(value):.4f}"

        best = ratio(controls, 0)
        tail = ratio(controls, 1)
        payback = ""
        fresh = fresh_tail = ""
        if operation in PAIRS:
            # Include both prepared orders in setup. The fresh writer even
            # gets its selected list for free. Never discard a losing run.
            controls_fresh = [
                stats[i, n, f"{shape}.{PAIRS[operation]}", route] for i in trials
            ]
            fresh = fmt(
                typical(
                    [a[0] / b[0] for a, b in zip(controls_fresh, times, strict=True)]
                )
            )
            fresh_tail = fmt(
                typical(
                    [
                        Fraction(a[1], b[1])
                        for a, b in zip(controls_fresh, times, strict=True)
                    ]
                )
            )
            savings = [a[0] - b[0] for a, b in zip(controls_fresh, times, strict=True)]
            crossings = [
                ceil(stats[i, n, f"{shape}.prepare", route][0] / save)
                if save > 0
                else float("inf")
                for i, save in zip(trials, savings, strict=True)
            ]
            middle = sorted(crossings)[runs // 2]
            payback = "never" if middle == float("inf") else middle

        size, fingerprint = sizes[content_key(n, task, route)]
        return dict(
            rows=n,
            task=task,
            route=route,
            bytes=size,
            fingerprint=f"{fingerprint:016x}",
            retained=retained[n, task, route],
            median_us=fmt(typical([t[0] for t in times]) / 1000),
            p95_us=fmt(typical([t[1] for t in times]) / 1000),
            vs_json=fmt(ratio([host + "-json"], 0)),
            vs_best_json=fmt(best),
            p95_vs_best_json=fmt(tail),
            vs_general=fmt(ratio([route.split("-")[0] + "-general"], 0)),
            p95_vs_general=fmt(ratio([route.split("-")[0] + "-general"], 1)),
            vs_portable=fmt(ratio(["py-" + format_name(route)], 0))
            if route.startswith("native-")
            else "",
            p95_vs_portable=fmt(ratio(["py-" + format_name(route)], 1))
            if route.startswith("native-")
            else "",
            vs_fresh=fresh,
            p95_vs_fresh=fresh_tail,
            median_ge10=int(best >= 10),
            p95_ge10=int(tail >= 10),
            payback_reads=payback,
        )

    return [describe(*case) for case in expected]


def compare(left, right):
    pairs = list(zip(left, right, strict=True))
    for a, b in pairs:
        if any(
            a[k] != b[k]
            for k in ("rows", "task", "route", "bytes", "fingerprint", "retained")
        ):
            raise ValueError("forwarding workloads or retained sizes differ")
    for route in sorted(
        {a["route"] for a, _ in pairs if format_name(a["route"]) != "json"}
    ):
        eligible = [p for p in pairs if p[0]["route"] == route]
        med = sum(a["median_ge10"] and b["median_ge10"] for a, b in eligible)
        both = sum(all(r["median_ge10"] and r["p95_ge10"] for r in p) for p in eligible)
        print(
            f"{route} vs fastest JSON in its runtime reached 10x in both studies "
            f"for {med}/{len(eligible)} medians and {both}/{len(eligible)} including p95."
        )
