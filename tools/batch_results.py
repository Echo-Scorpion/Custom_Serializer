"""Validate complete reads and separate round-trip savings from codec gains."""

from collections import defaultdict
from fractions import Fraction

if __package__:
    from .evidence import check_design, record_run, typical
    from .pilot_protocol import STREAMS, Writer
else:
    from evidence import check_design, record_run, typical
    from pilot_protocol import STREAMS, Writer

HEADER = "run rows initial chunk route sample calls bytes wire_bytes first_ns viewport_ns total_ns".split()


def scenarios():
    regular = [
        (count, width, width)
        for count in STREAMS
        for width in STREAMS
        if width <= count
    ]
    return [*regular, (200, 16, 184)]


def requests(count, initial, width):
    return 1 + (count - initial + width - 1) // width


def routes(native, fast):
    # Both Python backends implement the same General route. No unchecked readers.
    choices = {"general": Writer.GENERAL, "json": Writer.JSON}
    if fast:
        choices.update(orjson=Writer.ORJSON, msgspec=Writer.MSGSPEC)
    return choices


def summarize(rows, *, runs, samples, native, fast, seen=None, timings=None):
    check_design(runs, samples, native, fast)
    writers = routes(native, fast)
    expected = {(*case, name) for case in scenarios() for name in writers}
    series = defaultdict(dict)
    sizes = {}
    for (
        run,
        n,
        initial,
        width,
        name,
        i,
        calls,
        size,
        wire,
        first,
        viewport,
        total,
    ) in rows:
        key = (n, initial, width, name)
        if (
            key not in expected
            or not 1 <= run <= runs
            or not 0 <= i < samples
            or calls != requests(n, initial, width)
            or not calls <= size <= calls * (1 << 20)
            or wire != size + 36 * calls
            or not 0 < first <= viewport <= total
        ):
            raise ValueError(f"invalid range sample {key}")
        if sizes.setdefault((n, calls, name == "general"), size) != size:
            raise ValueError("changed range payload size")
        group = series[run, key]
        if i in group:
            raise ValueError("duplicate range sample")
        group[i] = (first, viewport, total)
    if len(series) != len(expected) * runs or any(
        len(group) != samples for group in series.values()
    ):
        raise ValueError("incomplete range series")
    trials = range(1, runs + 1)
    stats = {}
    for run in trials:
        if seen is not None:
            # Total is the scored clock. A different first-page timestamp
            # cannot turn identical end-to-end observations into a repeat.
            record_run(
                seen,
                ((key, [s[-1] for s in series[run, key].values()]) for key in expected),
            )
        for key in expected:
            group = series[run, key]
            columns = tuple(zip(*group.values(), strict=True))
            p95 = sorted(columns[2])[(95 * samples + 99) // 100 - 1]
            stats[run, key] = (*map(typical, columns), Fraction(p95))

    summary = []
    for key in sorted(expected):
        n, initial, width, name = key
        calls = requests(n, initial, width)
        size = sizes[n, calls, name == "general"]
        if calls < n and size >= sizes[n, n, name == "general"]:
            raise ValueError("grouped ranges should remove repeated headers")
        observed = [stats[run, key] for run in trials]
        if timings is not None:
            timings[key] = {"total": [v[-2:] for v in observed]}
        times = {
            label: f"{float(typical(values) / 1000):.4f}"
            for label, values in zip(
                ("first_us", "viewport_us", "median_us", "p95_us"),
                zip(*observed, strict=True),
                strict=True,
            )
        }

        def gains(control, metric=2, *, plan=key[:3], observed=observed):
            return [
                stats[run, (*plan, control)][metric] / observed[run - 1][metric]
                for run in trials
            ]

        def ratio(values):
            return f"{float(typical(values)):.4f}"

        individual = (n, 1, 1)
        serial = gains(name, plan=individual)
        json = gains("json")
        summary.append(
            dict(
                rows=n,
                initial=initial,
                chunk=width,
                route=name,
                calls=calls,
                bytes=size,
                wire_bytes=size + 36 * calls,
                **times,
                vs_serial=ratio(serial),
                p95_vs_serial=ratio(gains(name, 3, plan=individual)),
                first_vs_serial=ratio(gains(name, 0, plan=individual)),
                viewport_vs_serial=ratio(gains(name, 1, plan=individual)),
                vs_json=ratio(json),
                vs_orjson=ratio(gains("orjson")) if fast else "",
                vs_msgspec=ratio(gains("msgspec")) if fast else "",
                serial_ge10_runs=sum(g >= 10 for g in serial),
                serial_ge10=int(typical(serial) >= 10),
                median_ge10=int(typical(json) >= 10),
            )
        )
    return summary


def compare(left, right):
    pairs = list(zip(left, right, strict=True))
    for a, b in pairs:
        if any(
            a[k] != b[k]
            for k in ("rows", "initial", "chunk", "route", "bytes", "wire_bytes")
        ):
            raise ValueError("different range workloads")
    for label, eligible, flag in (
        (
            "General vs equally grouped checked JSON",
            [p for p in pairs if p[0]["route"] == "general"],
            "median_ge10",
        ),
        (
            "Grouping vs individual requests with the same writer",
            [p for p in pairs if p[0]["chunk"] > 1],
            "serial_ge10",
        ),
    ):
        hits = sum(a[flag] and b[flag] for a, b in eligible)
        print(f"{label} reached 10x in {hits}/{len(eligible)} cases in both studies")
