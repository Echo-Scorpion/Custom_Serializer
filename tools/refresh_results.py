"""Compare checked refreshes with equal authority, payload and application work."""

from array import array
from collections import defaultdict
from fractions import Fraction
from functools import lru_cache, partial
from typing import NamedTuple

if __package__:
    from .evidence import (
        check_design,
        compare_writers,
        record_run,
        typical,
        writer_scores,
    )
    from .forward_results import routes as forward_routes
    from .forward_results import runtime
else:
    from evidence import (
        check_design,
        compare_writers,
        record_run,
        typical,
        writer_scores,
    )
    from forward_results import routes as forward_routes
    from forward_results import runtime

HEADER = (
    "run rows task route sample seed_bytes seed_fingerprint bytes fingerprint "
    "prepare_ns write_ns read_ns"
).split()
SPARSE_HEADER = [*HEADER, "copy_ns"]
JSON = ("json", "orjson", "msgspec")
POLICIES = ("scan", "adjust")
STAGES = ("prepare", "write", "read", "combined", "with_setup")


def inputs(packages):
    names = [
        "refresh.py",
        "refresh.mjs",
        "refresh_controls.py",
        "json_rows.py",
        "json.mjs",
        "sampling.mjs",
        "producer.py",
        "stock.py",
        "stock.ts",
        "refresh-rows.json",
        "plan.json",
        "pilot_protocol.py",
        "protocol.mjs",
    ]
    if not packages:
        names.extend(("custom_serializer.py", "index.ts"))
    return names


def checked_inputs(packages):
    return [*inputs(packages), "writer_checks.py", "writer_checks.mjs"]


def scenarios():
    return [
        (n, event, changes(n, event))
        for n in (1, 16, 200, 500, 2048)
        for event in ("repeat", "empty", "one", "few", "half", "all", "replace")
        if n > 1 or event not in ("few", "half", "all")
    ]


def changes(n, event):
    return {
        "repeat": 0,
        "empty": 0,
        "one": 1,
        "few": 4,
        "half": n // 2,
        "all": n,
        "replace": n,
    }[event]


def routes(native, fast):
    result = [*forward_routes(native, fast), "js-v8"]
    if fast:
        result.append("py-msgpack")
    return result


def checked_routes(native, fast):
    names = routes(native, fast)
    return [
        *names,
        *(c + ".checked" for c in names if encoding(c) in ("json", "msgpack", "v8")),
    ]


def sparse_routes(native, fast):
    # Keep the original controls in the race. Do not infer an advantage from
    # giving only the binary receivers a cheaper way to keep old revisions.
    names = checked_routes(native, fast)
    return [
        *names,
        *(
            c.removesuffix(".checked")
            + ".sparse"
            + (".checked" if c.endswith(".checked") else "")
            for c in names
            if runtime(c) == "py"
        ),
    ]


class Receiver(NamedTuple):
    backend: str
    format: str
    checked: bool
    sparse: bool
    min_rows: int


@lru_cache(maxsize=64)
def receiver(name):
    source = name.removesuffix(".checked")
    backend, fmt = source.removesuffix(".sparse").split("-")
    sparse = source.endswith(".sparse")
    return Receiver(
        backend, fmt, name.endswith(".checked"), sparse, 128 if sparse else 1
    )


def python_receivers(names):
    return {name: receiver(name)._asdict() for name in names if runtime(name) == "py"}


def cases(native, fast, *, checked=False, sparse=False):
    select = sparse_routes if sparse else checked_routes if checked else routes
    names = select(native, fast)
    for n, event, _ in scenarios():
        for route in names:
            if n < receiver(route).min_rows:
                continue
            for policy in POLICIES:
                yield n, f"{event}.{policy}", route


def encoding(route):
    fmt = receiver(route).format
    return "json" if fmt in JSON else fmt


def packet(n, event, route):
    # CSD1 replacements use General on every initial layout.
    fmt = encoding(route)
    if fmt == "compact" and event not in ("repeat", "replace"):
        fmt = "general"
    return n, event, fmt


def summarize(
    rows,
    *,
    runs,
    samples,
    native,
    fast,
    seen=None,
    checked=False,
    sparse=False,
    timings=None,
):
    check_design(runs, samples, native, fast)
    expected = list(cases(native, fast, checked=checked, sparse=sparse))
    allowed, payloads = set(expected), {}
    stamps = {}
    stages = (*STAGES, "copy") if sparse else STAGES
    width = 4 if sparse else 3
    series = {}
    for (
        run,
        n,
        task,
        route,
        index,
        size,
        stamp,
        amount,
        fingerprint,
        *durations,
    ) in rows:
        case = n, task, route
        if (
            case not in allowed
            or not 1 <= run <= runs
            or not 0 <= index < samples
            or not 0 < size <= 64 << 20
            or not 0 < amount <= 64 << 20
            or not 0 <= stamp < 1 << 64
            or not 0 <= fingerprint < 1 << 64
            or len(durations) != width
            or not all(0 < value < 1 << 63 for value in durations)
        ):
            raise ValueError("invalid refresh sample")
        event = task.split(".")[0]
        for key, value in (
            (packet(n, "repeat", route), (size, stamp)),
            (packet(n, event, route), (amount, fingerprint)),
        ):
            if payloads.setdefault(key, value) != value:
                raise ValueError("inconsistent refresh payload")
            # Compatible routes share a packet key. Distinct streams,
            # formats and events must not reuse the same wire observation.
            if sparse and stamps.setdefault(value, key) != key:
                raise ValueError("refresh payload reused across distinct packets")
        if event != "repeat" and (size, stamp) == (amount, fingerprint):
            raise ValueError("missing revision advance")
        key = run, case
        if key not in series:
            series[key] = array("Q", [0]) * (width * samples)
        values = series[key]
        at = width * index
        if values[at]:
            raise ValueError("duplicate sample")
        for offset, value in enumerate(durations):
            values[at + offset] = value

    used = set() if seen is None else seen
    trials = range(1, runs + 1)
    stats = {}
    for run in trials:
        processes = defaultdict(list)
        for case in expected:
            values = series.pop((run, case), None)
            if values is None or 0 in values:
                raise ValueError("incomplete refresh study")
            prep, write, read = (values[i::width] for i in range(3))
            columns = list(zip(prep, write, read, strict=True))
            clocks = (
                prep,
                write,
                read,
                [b + c for _, b, c in columns],
                [sum(row) for row in columns],
            )
            if sparse:
                clocks += (values[3::width],)
            for stage, durations in zip(stages, clocks, strict=True):
                ordered = sorted(durations)
                stats[run, *case, stage] = (
                    typical(ordered),
                    ordered[(95 * samples - 1) // 100],
                )
                processes[runtime(case[-1]), stage].append(((stage, case), ordered))
        for process in processes.values():
            record_run(used, process)

    eligible = defaultdict(list)
    for n, task, route in expected:
        if encoding(route) in ("json", "msgpack", "v8") and not route.endswith(
            ".checked"
        ):
            eligible[n, task, runtime(route)].append(route)

    def describe(n, task, route):
        event = task.split(".")[0]
        scan = event + ".scan"
        if timings is not None:
            timings[n, task, route] = {
                stage: [stats[r, n, task, route, stage] for r in trials]
                for stage in stages
            }
        controls = eligible[n, task, runtime(route)]
        json_only = [c for c in controls if encoding(c) == "json"]

        def ratio(stage, column, choices=controls, control_task=task):
            return typical(
                [
                    Fraction(
                        min(
                            stats[r, n, control_task, c, stage][column] for c in choices
                        ),
                        stats[r, n, task, route, stage][column],
                    )
                    for r in trials
                ]
            )

        def fmt(x):
            return f"{float(x):.4f}"

        def time(stage, column):
            return fmt(
                typical([stats[r, n, task, route, stage][column] for r in trials])
                / 1000
            )

        seed_bytes, seed_hash = payloads[packet(n, "repeat", route)]
        amount, fingerprint = payloads[packet(n, event, route)]
        result = dict(
            rows=n,
            task=task,
            route=route,
            changes=changes(n, event),
            seed_bytes=seed_bytes,
            seed_fingerprint=f"{seed_hash:016x}",
            bytes=amount,
            fingerprint=f"{fingerprint:016x}",
        )
        if checked:
            result["writer_input"] = "trusted" if route in controls else "checked"
        for stage in stages:
            prefix = "" if stage == "read" else stage + "_"
            best, tail = ratio(stage, 0), ratio(stage, 1)
            result[prefix + ("median_us" if not prefix else "us")] = time(stage, 0)
            result[prefix + "p95_us"] = time(stage, 1)
            result[prefix + "vs_best"] = fmt(best)
            result[prefix + "p95_vs_best"] = fmt(tail)
            result[prefix + "median_ge10"] = int(best >= 10)
            result[prefix + "p95_ge10"] = int(tail >= 10)
            if checked:
                writer_scores(
                    result,
                    lambda names, k, s=stage: ratio(s, k, names),
                    controls,
                    prefix=prefix,
                )
        result.update(
            vs_best_json=fmt(ratio("read", 0, json_only)),
            p95_vs_best_json=fmt(ratio("read", 1, json_only)),
            vs_scan=fmt(ratio("read", 0, [route], scan)),
            p95_vs_scan=fmt(ratio("read", 1, [route], scan)),
        )
        return result

    return [describe(*case) for case in expected]


summarize_checked = partial(summarize, checked=True)
summarize_sparse = partial(summarize, checked=True, sparse=True)


def compare(left, right):
    pairs = list(zip(left, right, strict=True))
    for a, b in pairs:
        if any(
            a[k] != b[k]
            for k in (
                "rows",
                "task",
                "route",
                "changes",
                "bytes",
                "fingerprint",
                "seed_bytes",
                "seed_fingerprint",
            )
        ):
            raise ValueError("refresh workloads differ")
    for name in sorted(
        {a["route"] for a, _ in pairs if encoding(a["route"]) in ("general", "compact")}
    ):
        for policy in POLICIES:
            group = [
                pair
                for pair in pairs
                if pair[0]["route"] == name and pair[0]["task"].endswith("." + policy)
            ]
            for prefix, phase in (
                ("", "approval"),
                ("combined_", "write and approval"),
                ("with_setup_", "including first page"),
            ):
                compare_writers(f"{name} {policy} {phase}", group, prefix)
            if "copy_us" in group[0][0]:
                compare_writers(f"{name} {policy} copy rows", group, "copy_")
