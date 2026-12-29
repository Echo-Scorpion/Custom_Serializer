"""Validate and summarize whole-path measurements from the inventory pilot."""

import csv
import gzip
import hashlib
import io
import json
from collections import defaultdict
from collections.abc import Callable
from fractions import Fraction
from types import ModuleType
from typing import NamedTuple

if __package__:
    from . import batch_results, column_results, forward_results, refresh_results
    from .evidence import check_design, record_run, typical
    from .pilot_protocol import STREAMS, Writer
else:
    import batch_results
    import column_results
    import forward_results
    import refresh_results
    from evidence import check_design, record_run, typical
    from pilot_protocol import STREAMS, Writer

HEADER = "run rows task changed route sample bytes prepare_ns write_ns relay_ns read_ns html_ns total_ns".split()
PIPE = (0, "empty", 0, "pipe")


class WriterStudy(NamedTuple):
    version: str
    results: ModuleType
    inputs: Callable
    compute: Callable
    routes: Callable
    helpers: tuple[str, ...]
    javascript: dict | None = None
    header: list[str] | None = None


# New runs and archive replay use the same manifest. Old archives retain
# their original input lists, route sets and report columns.
CHECKS = ("json_rows.py", "writer_checks.py", "writer_checks.mjs")
WRITERS = {
    "forward": WriterStudy(
        "forward",
        forward_results,
        forward_results.inputs,
        forward_results.summarize,
        forward_results.routes,
        ("json_rows.py",),
    ),
    "columns": WriterStudy(
        "columns-v3",
        column_results,
        column_results.checked_inputs,
        column_results.summarize_checked,
        column_results.checked_python_routes,
        CHECKS,
        column_results.checked_routes(column_results.JS_ROUTES),
    ),
    "refresh": WriterStudy(
        "refresh-v3",
        refresh_results,
        refresh_results.checked_inputs,
        refresh_results.summarize_sparse,
        refresh_results.sparse_routes,
        (*CHECKS, "refresh_controls.py"),
        header=refresh_results.SPARSE_HEADER,
    ),
}
ARCHIVES = {
    **{
        study.version: (study.results, study.inputs, study.compute)
        for study in WRITERS.values()
    },
    "columns": (column_results, column_results.inputs, column_results.summarize),
    "columns-v2": (
        column_results,
        column_results.client_inputs,
        column_results.summarize_clients,
    ),
    "refresh": (refresh_results, refresh_results.inputs, refresh_results.summarize),
    "refresh-v2": (
        refresh_results,
        refresh_results.checked_inputs,
        refresh_results.summarize_checked,
    ),
}


def writer_header(name):
    for study in WRITERS.values():
        if study.version == name and study.header is not None:
            return study.header
    return ARCHIVES[name][0].HEADER


def scenarios():
    cases = []
    for n in STREAMS:
        cases.extend([(n, "open", 0), (n, "fresh", 0)])
        for changed in sorted({0, 1, min(8, n), n}):
            cases.extend((n, task, changed) for task in ("full", "known", "discover"))
    return cases


def routes(native, fast):
    # Writer ID, JSON receiver mode. A binary route never drops validation.
    choices = {
        "json": (Writer.JSON, "checked"),
        "json-basic": (Writer.JSON, "basic"),
        "general": (Writer.GENERAL, "binary"),
    }
    if native:
        choices["portable"] = (Writer.PORTABLE, "binary")
    if fast:
        for name, writer in (("orjson", Writer.ORJSON), ("msgspec", Writer.MSGSPEC)):
            choices[name] = (writer, "checked")
            choices[name + "-basic"] = (writer, "basic")
    return choices


def size_key(n, task, k, name):
    # All JSON writers in the pilot use the same compact UTF-8 form.
    # Detect a control accidentally doing less (or more) work.
    binary = name in ("general", "portable")
    patch = task in ("known", "discover")
    return n, k, binary, patch


def summarize(rows, *, runs, samples, native, fast, seen=None, timings=None):
    check_design(runs, samples, native, fast)
    choices = routes(native, fast)
    cases = scenarios()
    expected = {(n, task, k, name) for n, task, k in cases for name in choices}
    expected.add(PIPE)
    sizes = {}
    groups = defaultdict(dict)
    for (
        run,
        n,
        task,
        k,
        name,
        i,
        size,
        prepare,
        write,
        relay,
        read,
        html,
        total,
    ) in rows:
        key = n, task, k, name
        if (
            key not in expected
            or not 1 <= run <= runs
            or not 0 <= i < samples
            or not 0 <= size <= 1 << 20
            or ((size == 0) != (key == PIPE))
            or (key == PIPE and any((prepare, write, read, html)))
            or min(prepare, write, relay, read, html) < 0
            or prepare + write > relay
            or relay + read + html > total
            or total <= 0
        ):
            raise ValueError(f"invalid case or stage timing {key}")
        if sizes.setdefault(size_key(*key), size) != size:
            raise ValueError(f"payload size changed {key}")
        group = groups[(run, *key)]
        if i in group:
            raise ValueError("duplicate sample")
        group[i] = (prepare, write, relay, read, html, total)
    if len(groups) != runs * len(expected) or any(
        len(g) != samples for g in groups.values()
    ):
        raise ValueError("incomplete study")
    if seen is not None:
        for run in range(1, runs + 1):
            # Neither a fresh empty exchange nor a different stage breakdown
            # makes a replay of the measured response times independent.
            record_run(
                seen,
                (
                    (case, [s[-1] for s in groups[run, *case].values()])
                    for case in expected
                    if case != PIPE and not case[-1].endswith("-basic")
                ),
            )
    stats = {}
    for key, group in groups.items():
        columns = tuple(zip(*group.values(), strict=True))
        p95 = sorted(columns[-1])[(95 * samples + 99) // 100 - 1]
        # Pair timings within each response. The relay already includes writing.
        # This sensitivity check does not change any measured speedup.
        other = typical(
            [total - write - read for _, write, _, read, _, total in group.values()]
        )
        stats[key] = [
            *(typical(c) for c in columns[:-1]),
            other,
            typical(columns[-1]),
            Fraction(p95),
        ]
    summary = []
    for n, task, k, name in sorted(expected):
        trial = [stats[(run, n, task, k, name)] for run in range(1, runs + 1)]
        size = sizes[size_key(n, task, k, name)]
        if timings is not None:
            timings[n, task, k, name] = {
                "total": [v[-2:] for v in trial],
                "residual": [v[-3] for v in trial],
            }

        times = {
            label: f"{float(typical(column) / 1000):.4f}"
            for label, column in zip(
                (
                    "prepare_us",
                    "write_us",
                    "relay_us",
                    "read_us",
                    "html_us",
                    "other_us",
                    "median_us",
                    "p95_us",
                ),
                zip(*trial, strict=True),
                strict=True,
            )
        }

        def gains(control, part=-2, job=task, trial=trial, n=n, k=k):
            if not n or control not in choices:
                return []
            return [
                stats[(i, n, job, k, control)][part] / t[part]
                for i, t in enumerate(trial, 1)
            ]

        def ratio(values):
            return f"{float(typical(values)):.4f}" if values else ""

        matched = gains("json")
        full = gains("json", job="full") if task in ("discover", "known") else []
        summary.append(
            dict(
                rows=n,
                task=task,
                changed=k,
                route=name,
                bytes=size,
                **times,
                vs_json=ratio(matched),
                p95_vs_json=ratio(gains("json", -1)),
                vs_json_basic=ratio(gains("json-basic")),
                vs_orjson=ratio(gains("orjson")),
                vs_msgspec=ratio(gains("msgspec")),
                vs_orjson_basic=ratio(gains("orjson-basic")),
                vs_msgspec_basic=ratio(gains("msgspec-basic")),
                vs_json_full=ratio(full),
                full_median_ge10=int(typical(full) >= 10) if full else "",
                at_least_10x_runs=sum(g >= 10 for g in matched) if matched else "",
                zero_codec_ge10_runs=sum(
                    10 * result[-3] <= stats[(run, n, task, k, "json")][-2]
                    for run, result in enumerate(trial, 1)
                )
                if matched
                else "",
                median_ge10=int(typical(matched) >= 10) if matched else "",
            )
        )
    return summary


def summary_bytes(summary):
    text = io.StringIO()
    writer = csv.DictWriter(text, fieldnames=list(summary[0]), lineterminator="\n")
    writer.writeheader()
    writer.writerows(summary)
    return text.getvalue().encode("ascii")


def read_rows(data, header=HEADER):
    reader = csv.reader(data)
    if next(reader, None) != header:
        raise ValueError("invalid columns")
    labels = {i for i, field in enumerate(header) if field in ("task", "route")}
    for row in reader:
        if len(row) != len(header):
            raise ValueError("invalid row")
        yield tuple(x if i in labels else int(x) for i, x in enumerate(row))


def checksum(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def metadata(folder):
    return json.loads((folder / "study.json").read_text(encoding="utf8"))


def paired_metadata(first, second):
    a, b = metadata(first), metadata(second)
    first_digest = a.pop("sample_sha256")
    second_digest = b.pop("sample_sha256")
    if first_digest == second_digest:
        raise ValueError("same samples cannot count twice")
    if a != b:
        raise ValueError("different designs, clients or runtime versions")
    return dict(a, sample_sha256=first_digest), dict(b, sample_sha256=second_digest)


def compare(first, second):
    a, b = paired_metadata(first, second)
    seen = set()
    left = verify(first, seen=seen, info=a)
    right = verify(second, seen=seen, info=b)
    if a.get("study") == "batch":
        return batch_results.compare(left, right)
    if a.get("study") in ARCHIVES:
        return ARCHIVES[a["study"]][0].compare(left, right)
    # Summaries are in canonical case order. Count just General with
    # its matched control, then report the separate strategy comparison.
    pairs = []
    for x, y in zip(left, right, strict=True):
        if any(x[k] != y[k] for k in ("rows", "task", "changed", "route", "bytes")):
            raise ValueError("different pilot workloads")
        if x["route"] == "general":
            pairs.append((x, y))
    for label, key in [
        ("General vs matched JSON", "median_ge10"),
        ("General delta vs full JSON", "full_median_ge10"),
    ]:
        eligible = [pair for pair in pairs if pair[0][key] != ""]
        hits = sum(all(row[key] for row in pair) for pair in eligible)
        print(f"{label} reached 10x in {hits}/{len(eligible)} cases in both studies")
    within = sum(row["zero_codec_ge10_runs"] for pair in pairs for row in pair)
    total = 2 * len(pairs) * a["design"]["runs"]
    print(
        f"With zero write and read time and other times held fixed, "
        f"{within}/{total} process medians would fit one tenth of matched JSON time."
    )


def analyze(samples, info, seen=None, *, timings=None):
    name = info.get("study", "inventory")
    design = info.get("design")
    if not isinstance(design, dict) or set(design) != {
        "runs",
        "samples",
        "native",
        "fast",
    }:
        raise ValueError("invalid pilot design")
    if name == "batch":
        header, compute = batch_results.HEADER, batch_results.summarize
    elif isinstance(name, str) and name in ARCHIVES:
        results, files, compute = ARCHIVES[name]
        forward_results.validate_metadata(info, files=files)
        header = writer_header(name)
    elif name == "inventory":
        header, compute = HEADER, summarize
    else:
        raise ValueError("unknown inventory study")
    return compute(
        read_rows(samples, header),
        **design,
        seen=set() if seen is None else seen,
        timings=timings,
    )


def verify(directory, *, seen=None, timings=None, info=None):
    if info is None:
        info = metadata(directory)
    if checksum(directory / "samples.csv.gz") != info["sample_sha256"]:
        raise ValueError("inventory sample digest does not match")
    with gzip.open(
        directory / "samples.csv.gz", "rt", encoding="ascii", newline=""
    ) as f:
        summary = analyze(f, info, seen, timings=timings)
    if summary_bytes(summary) != (directory / "summary.csv").read_bytes():
        raise ValueError("summary does not match saved samples")
    n = len(summary) * info["design"]["runs"] * info["design"]["samples"]
    name = info.get("study", "inventory")
    print(
        f"Verified {n:,} samples across {len(summary)} matched {name} cases.",
        flush=True,
    )
    return summary
