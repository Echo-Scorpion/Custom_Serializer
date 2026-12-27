"""Validate complete reads and separate round-trip savings from codec gains."""

from collections import defaultdict
from fractions import Fraction

if __package__:
    from .evidence import check_design, record_run, typical
    from .pilot_protocol import STREAMS, Writer
else:
    from evidence import check_design, record_run, typical
    from pilot_protocol import STREAMS, Writer

HEADER = "run rows chunk route sample calls bytes wire_bytes first_ns viewport_ns total_ns".split()


def scenarios():
    return [(count, width) for count in STREAMS for width in STREAMS if width <= count]


def routes(native, fast):
    # Both Python backends implement the same General route. No unchecked readers.
    choices = {"general": Writer.GENERAL, "json": Writer.JSON}
    if fast:
        choices.update(orjson=Writer.ORJSON, msgspec=Writer.MSGSPEC)
    return choices


def summarize(rows, *, runs, samples, native, fast, seen=None):
    check_design(runs, samples, native, fast)
    writers = routes(native, fast)
    expected = {(n, width, name) for n, width in scenarios() for name in writers}
    series = defaultdict(dict)
    sizes = {}
    for run, n, width, name, i, calls, size, wire, first, viewport, total in rows:
        key = (n, width, name)
        if (
            key not in expected
            or not 1 <= run <= runs
            or not 0 <= i < samples
            or calls != (n + width - 1) // width
            or not calls <= size <= calls * (1 << 20)
            or wire != size + 36 * calls
            or not 0 < first <= viewport <= total
        ):
            raise ValueError(f"invalid range sample {key}")
        if sizes.setdefault((n, width, name == "general"), size) != size:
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
            record_run(seen, ((key, series[run, key].values()) for key in expected))
        for key in expected:
            group = series[run, key]
            columns = tuple(zip(*group.values(), strict=True))
            p95 = sorted(columns[2])[(95 * samples + 99) // 100 - 1]
            stats[run, key] = (*map(typical, columns), Fraction(p95))

    summary = []
    for key in sorted(expected):
        n, width, name = key
        size = sizes[n, width, name == "general"]
        calls = (n + width - 1) // width
        if width > 1 and size >= sizes[n, 1, name == "general"]:
            raise ValueError("grouped ranges should remove repeated headers")
        observed = [stats[run, key] for run in trials]
        times = {
            label: f"{float(typical(values) / 1000):.4f}"
            for label, values in zip(
                ("first_us", "viewport_us", "median_us", "p95_us"),
                zip(*observed, strict=True),
                strict=True,
            )
        }

        def gains(control, chunk, metric=2, n=n, observed=observed):
            return [
                stats[run, (n, chunk, control)][metric] / observed[run - 1][metric]
                for run in trials
            ]

        def ratio(values):
            return f"{float(typical(values)):.4f}"

        serial = gains(name, 1)
        json = gains("json", width)
        summary.append(
            dict(
                rows=n,
                chunk=width,
                route=name,
                calls=calls,
                bytes=size,
                wire_bytes=size + 36 * calls,
                **times,
                vs_serial=ratio(serial),
                p95_vs_serial=ratio(gains(name, 1, 3)),
                first_vs_serial=ratio(gains(name, 1, 0)),
                viewport_vs_serial=ratio(gains(name, 1, 1)),
                vs_json=ratio(json),
                vs_orjson=ratio(gains("orjson", width)) if fast else "",
                vs_msgspec=ratio(gains("msgspec", width)) if fast else "",
                serial_ge10_runs=sum(g >= 10 for g in serial),
                serial_ge10=int(typical(serial) >= 10),
                median_ge10=int(typical(json) >= 10),
            )
        )
    return summary


def compare(left, right):
    pairs = list(zip(left, right, strict=True))
    for a, b in pairs:
        if any(a[k] != b[k] for k in ("rows", "chunk", "route", "bytes", "wire_bytes")):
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
