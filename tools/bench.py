"""Run interleaved release benchmarks and retain every sample. Standard library only."""

import argparse
import csv
import gzip
import io
import json
import math
import os
import statistics
import subprocess
import tempfile
from collections import defaultdict
from dataclasses import dataclass
from fractions import Fraction
from pathlib import Path

if __package__:
    from .evidence import record_run
else:
    from evidence import record_run

ROOT = Path(__file__).resolve().parents[1]
CALLS_PER_SAMPLE = {"1": 96, "16": 8}
CODECS = ("json", "postcard", "general", "compact", "columnar", "fixed")
CONTROLS = frozenset(
    ("json", "json_stream", "postcard", "copy_frame", "clone_rows", "decoded")
)
OWNERS = ("borrow", "owned", "inline")
TRANSFERS = (
    "json",
    "postcard",
    "general",
    "delta",
    "delta_reuse",
    "known_delta",
    "known_delta_reuse",
    "capped",
)


def index_cases(*, legacy=False):
    counts = ("1", "16", "200", "4096") if legacy else ("1", "16", "200", "500", "4096")
    codecs = ("json", "general", "compact")
    if not legacy:
        codecs += ("postcard",)
    for count in counts:
        for op in ("build", "vector", "scan", "lookup", "page", "serialize_page"):
            for codec in codecs:
                yield "index", count, op, codec
        yield "index", count, "lookup", "decoded"


def transport_cases():
    for n in ("1", "200", "500", "4096"):
        for order in ("range", "scattered", "repeated"):
            for stage in ("capture", "send", "fresh", "packet"):
                for codec in ("json", "postcard", "general", "compact"):
                    yield "transport", n, f"{stage}_{order}", codec
                    if stage in ("capture", "send") and codec in ("general", "compact"):
                        yield "transport", n, f"{stage}_{order}", codec + "_vectored"


def column_cases():
    for n in ("1", "16", "200", "500", "4096"):
        for shape in ("ledger", "stock", "key"):
            for stage, writers in (
                ("rows", ("general", "columnar", "staged", "staged_reuse")),
                ("ready", ("typed", "template")),
            ):
                for codec in ("json", "postcard", *writers):
                    yield "columns", n, f"{stage}_{shape}", codec


def row_writer(key):
    scope, n, task, _ = key
    return scope, n, "rows_" + task.split("_", 1)[1], "columnar"


def validation_cases():
    for n in ("1", "200", "500", "4096"):
        for shape in ("mixed", "ledger", "floats", "flags"):
            for codec in (
                "json",
                "postcard",
                "general",
                "dynamic",
                "check",
                "offsets",
                "compile",
            ):
                yield "validation", n, shape, codec


def page_cases():
    for n in ("1", "200", "500", "4096"):
        changes = ("all",) if n == "1" else ("sparse", "tenth", "all")
        for codec in ("json", "postcard", "general", "compact"):
            yield "pages", n, "capture", codec
            for order in ("sorted", "shuffled", "repeated"):
                for op in ("fresh", "select"):
                    yield "pages", n, f"{op}_{order}", codec
            for fraction in changes:
                for op in ("rebuild", "replace"):
                    yield "pages", n, f"{op}_{fraction}", codec


def exclusive_cases():
    for n in ("1", "200", "500", "4096"):
        changes = ("all",) if n == "1" else ("sparse", "tenth", "all")
        widths = ("same",) if n == "1" else ("same", "shift")
        for codec in ("json", "postcard", "general", "compact"):
            for fraction in changes:
                for width in widths:
                    for op in ("copy", "mutate", "staged", "apply"):
                        yield "exclusive", n, f"{op}_{fraction}_{width}", codec


def approval_cases():
    for count in ("1", "16", "200", "500", "4096"):
        n = int(count)
        for codec in ("json", "postcard", "general"):
            yield "approval", count, "load", codec
            for changes in sorted({0, 1, min(n, 4), n // 2, n}):
                for stage in ("write", "scan", "adjust"):
                    yield "approval", count, f"{stage}_{changes}", codec


def revision_cases():
    for n in ("1", "200", "500", "4096"):
        changes = ("none", "all") if n == "1" else ("none", "sparse", "tenth", "all")
        for codec in ("json", "postcard", "general"):
            for fraction in changes:
                for op in ("fresh", "select"):
                    yield "revisions", n, f"{op}_{fraction}", codec


def fresh_page(operation):
    return (
        operation.replace("select_", "fresh_")
        .replace("replace_", "rebuild_")
        .replace("mutate_", "copy_")
        .replace("apply_", "staged_")
    )


def calls(key):
    if key[0] == "transport":
        return 1
    if key[0] == "approval" and key[1] != "1":
        if key[2].endswith(("_0", "_1")):
            return 96
        if key[2].endswith("_4"):
            return 24
    if key[0] == "validation" and key[1] != "1":
        if key[2] == "ledger":
            return 32
        return 1 if key[1] == "4096" else 8
    if key[0] == "exclusive" and key[1] != "1":
        return {"sparse": 8, "tenth": 4, "all": 1}[key[2].split("_")[1]]
    if key[0] == "revisions" and key[1] != "1":
        return {"none": 96, "sparse": 16, "tenth": 8, "all": 1}[key[2].split("_")[1]]
    if key[0] == "index" and key[2] in ("lookup", "page", "serialize_page"):
        return 96
    return CALLS_PER_SAMPLE.get(key[1], 1)


def capped_payload(rows, operation):
    """Mirror the benchmark's discovery limit, including the last allowed change."""
    count = int(rows)
    if operation.startswith(("first_", "spread_", "last_")):
        changes = int(operation.split("_")[1])
    else:
        changes = {"unchanged": 0, "one_changed": 1, "all_changed": count}[operation]
    return "delta" if changes <= count // 8 else "general"


def sweep_cases():
    # Exercise both sides of the 25-row cutoff, including late discovery.
    for n in (
        0,
        1,
        4,
        8,
        12,
        16,
        20,
        24,
        25,
        26,
        28,
        32,
        36,
        40,
        48,
        56,
        64,
        80,
        100,
        150,
        200,
    ):
        for placement in ("spread",) if n in (0, 200) else ("first", "spread", "last"):
            for codec in TRANSFERS:
                yield "update", "200", f"{placement}_{n}", codec


def single_cases():
    for index in (0, 1, 191):
        for ownership in OWNERS:
            for mode in ("direct", "vector"):
                for codec in CODECS:
                    yield ownership, "1", f"{mode}_{index}", codec


def expected_cases(sizes, *, legacy=False):
    for rows in sizes:
        for codec in CODECS:
            for ownership in OWNERS:
                for operation in ("write", "reuse", "read", "refresh"):
                    yield ownership, rows, operation, codec
            yield "borrow", rows, "convert_write", codec
            if codec != "columnar":
                yield "borrow", rows, "stream_write", codec
        yield "borrow", rows, "write", "copy_frame"
        yield "owned", rows, "read", "clone_rows"
        yield "scan", rows, "quantity", "json"
        if not legacy:
            yield "scan", rows, "quantity", "json_stream"
            yield "scan", rows, "quantity", "postcard"
        yield "scan", rows, "quantity", "columnar"
        for action in ("unchanged", "one_changed", "all_changed"):
            if action == "all_changed" and rows == "1":
                continue
            for codec in TRANSFERS:
                yield "update", rows, action, codec


def load_samples(path, *, allow_legacy=False):
    data = defaultdict(lambda: defaultdict(list))
    sizes = {}
    with gzip.open(path, "rt", encoding="ascii", newline="") as f:
        for row in csv.DictReader(f):
            key = tuple(row[k] for k in ("ownership", "rows", "operation", "codec"))
            trial = int(row["trial"])
            ns = int(row["ns"])
            batch = int(row["batch"])
            if ns <= 0 or batch <= 0 or len(data[key][trial]) != int(row["iteration"]):
                raise ValueError("invalid sample or duplicate iteration")
            expected_batch = calls(key)
            length = int(row["bytes"])
            if batch != expected_batch or (
                length != 0 if key[3] == "clone_rows" else length <= 0
            ):
                raise ValueError("bad batch or byte count")
            if sizes.setdefault(key, int(row["bytes"])) != int(row["bytes"]):
                raise ValueError("payload size changed")
            data[key][trial].append(ns)
    if not data:
        raise ValueError("empty data")
    counts = {key[1] for key in data}
    sweep = all(key[0] == "update" for key in data)
    quick = counts == {"200"} and not sweep
    legacy = ()
    if all(key[0] == "columns" for key in data):
        cases = column_cases()
    elif all(key[0] == "validation" for key in data):
        cases = validation_cases()
    elif all(key[0] == "transport" for key in data):
        cases = transport_cases()
    elif all(key[0] == "index" for key in data):
        cases = index_cases()
        legacy = index_cases(legacy=True)
    elif all(key[0] == "pages" for key in data):
        cases = page_cases()
    elif all(key[0] == "exclusive" for key in data):
        cases = exclusive_cases()
    elif all(key[0] == "approval" for key in data):
        cases = approval_cases()
    elif all(key[0] == "revisions" for key in data):
        cases = revision_cases()
    elif counts == {"1"}:
        cases = single_cases()
    elif sweep:
        cases = sweep_cases()
    elif quick or counts == {"1", "16", "200", "4096"}:
        cases = expected_cases(counts)
        legacy = expected_cases(counts, legacy=True)
    else:
        raise ValueError("unexpected page sizes")
    # Only complete historical grids can be replayed. A new run always
    # requires all current controls, even if all of one codec went missing.
    if data.keys() != set(cases) and not (allow_legacy and data.keys() == set(legacy)):
        raise ValueError("missing or unexpected case")
    for key, trials in data.items():
        if key[0] == "columns" and key[3] not in ("json", "postcard", "general"):
            if sizes[key] != sizes[row_writer(key)]:
                raise ValueError("column writer output length differs from row encoder")
        if key[0] == "approval" and sizes[key] > 512 * 1024:
            raise ValueError("approval packet over 512 KiB")
        if key[0] == "approval" and key[2] != "load":
            edits = key[2].split("_")[1]
            written = ("approval", key[1], "write_" + edits, key[3])
            if sizes[key] != sizes[written]:
                raise ValueError("delta size differs between approval stages")
        if key[0] == "transport":
            order = key[2].split("_", 1)[1]
            base = (*key[:2], "packet_" + order, key[3].removesuffix("_vectored"))
            if sizes[key] <= 1 or sizes[key] != sizes[base]:
                raise ValueError(
                    "transport length differs from the reference packet plus acknowledgment"
                )
        if key[0] in ("pages", "revisions", "exclusive"):
            fresh = fresh_page(key[2])
            if sizes[key] != sizes[(*key[:2], fresh, key[3])]:
                raise ValueError("prepared page length differs from fresh output")
            if (
                key[0] == "exclusive"
                and sizes[key]
                != sizes[(*key[:2], "copy_" + key[2].split("_", 1)[1], key[3])]
            ):
                raise ValueError("prepared patch length differs from a fresh patch")
            if (
                fresh in ("fresh_sorted", "fresh_shuffled")
                and sizes[key] != sizes[(*key[:2], "capture", key[3])]
            ):
                raise ValueError("inconsistent prepared page lengths")
        if key[0] == "validation" and key[3] not in ("json", "postcard"):
            if sizes[key] != sizes[(*key[:3], "general")]:
                raise ValueError("validation paths read different General frames")
        if key[0] == "scan":
            codec = key[3].removesuffix("_stream")
            if sizes[key] != sizes[("borrow", key[1], "read", codec)]:
                raise ValueError("scan input size differs from the full batch")
        if key[0] == "index" and key[3] != "decoded":
            page = key[2] in ("page", "serialize_page")
            full = sizes[("index", key[1], "build", key[3])]
            target = sizes[("index", key[1], "page", key[3])] if page else full
            if (
                sizes[key] != target
                or target > full
                or (page and (int(key[1]) <= 16) != (full == target))
            ):
                raise ValueError("inconsistent index frame size")
        if key[2].startswith("direct_"):
            vector = (*key[:2], key[2].replace("direct_", "vector_"), key[3])
            if sizes[key] != sizes[vector]:
                raise ValueError("single-record reads use different frame sizes")
        if key[3] == "copy_frame" and sizes[key] != sizes[(*key[:3], "general")]:
            raise ValueError("copy control does not match frame size")
        if key[3] in ("known_delta", "delta_reuse", "known_delta_reuse"):
            if sizes[key] != sizes[(*key[:3], "delta")]:
                raise ValueError("delta size differs between equivalent strategies")
        if key[3] == "capped":
            selected = capped_payload(key[1], key[2])
            if sizes[key] != sizes[(*key[:3], selected)]:
                raise ValueError("capped strategy selected an unexpected payload size")
        expected = 11 if quick else (51 if key[1] == "4096" else 101)
        if any(len(s) != expected for s in trials.values()):
            raise ValueError("incomplete sample series")
    return data, sizes


@dataclass(frozen=True)
class ProcessTimes:
    """One study. Keep raw integer durations grouped by case and process."""

    sizes: dict
    medians: dict
    highs: dict
    counts: dict


def process_times(path, *, seen=None, allow_legacy=False):
    """Check raw samples and retain each process's integer batch timings."""
    data, sizes = load_samples(path, allow_legacy=allow_legacy)
    trials = set(next(iter(data.values())))
    if trials != set(range(1, len(trials) + 1)):
        raise ValueError("missing run")

    # Each process uses odd sample counts, so the median and nearest-rank
    # p95 are measured integer durations. Keep the common batch factor out
    # of ratios and round only for display. Cache the JSON and Postcard
    # statistics so each control is sorted only once.
    medians = {}
    highs = {}
    for key, series in data.items():
        if set(series) != trials:
            raise ValueError("unpaired series")
        medians[key] = {}
        highs[key] = {}
        for trial, samples in series.items():
            values = sorted(samples)
            medians[key][trial] = values[len(values) // 2]
            highs[key][trial] = values[math.ceil(len(values) * 0.95) - 1]

    if seen is not None:
        for trial in trials:
            record_run(seen, ((key, series[trial]) for key, series in data.items()))

    counts = {key: len(series[1]) for key, series in data.items()}
    return ProcessTimes(sizes, medians, highs, counts)


def summarize(path, *, seen=None):
    yield from summarize_times(process_times(path, seen=seen))


def summarize_times(times):
    sizes, medians, highs = times.sizes, times.medians, times.highs
    median = statistics.median
    trials = set(next(iter(medians.values())))
    for key in medians:
        batch = calls(key)
        control = (*key[:3], "json")
        gains = [Fraction(medians[control][t], medians[key][t]) for t in trials]
        tails = [Fraction(highs[control][t], highs[key][t]) for t in trials]
        post = medians.get((*key[:3], "postcard"))
        post_gain = median(post[t] / medians[key][t] for t in trials) if post else None
        extra = {}
        if key[0] == "columns":
            extra = dict(row_writer_x="", row_writer_p95_x="")
            if key[3] not in ("json", "postcard", "general"):
                row = row_writer(key)
                extra = dict(
                    row_writer_x=round(
                        median(medians[row][t] / medians[key][t] for t in trials), 4
                    ),
                    row_writer_p95_x=round(
                        median(highs[row][t] / highs[key][t] for t in trials), 4
                    ),
                )
        elif key[0] == "validation" and key[3] not in ("json", "postcard"):
            typed = (*key[:3], "general")
            extra["typed_x"] = round(
                median(medians[typed][t] / medians[key][t] for t in trials), 4
            )
            extra["typed_p95_x"] = round(
                median(highs[typed][t] / highs[key][t] for t in trials), 4
            )
        elif key[0] == "validation":
            extra = dict(typed_x="", typed_p95_x="")
        if key[0] in ("pages", "revisions", "exclusive"):
            ref = (*key[:2], fresh_page(key[2]))

            def relative(times, codec, ref=ref, key=key):
                ratios = [
                    Fraction(times[(*ref, codec)][t], times[key][t]) for t in trials
                ]
                return round(float(median(ratios)), 4)

            if key[0] == "exclusive":
                extra = dict(
                    copy_x=relative(medians, key[3]),
                    copy_p95_x=relative(highs, key[3]),
                    copy_json_x=relative(medians, "json"),
                    copy_postcard_x=relative(medians, "postcard"),
                )
            else:
                extra = dict(
                    same_codec_x=relative(medians, key[3]),
                    same_codec_p95_x=relative(highs, key[3]),
                    fresh_json_x=relative(medians, "json"),
                    fresh_postcard_x=relative(medians, "postcard"),
                )
        yield {
            "ownership": key[0],
            "rows": key[1],
            "operation": key[2],
            "codec": key[3],
            "bytes": sizes[key],
            "runs": len(trials),
            "median_ns": round(median(medians[key].values()) / batch, 2),
            "p95_ns": round(median(highs[key].values()) / batch, 2),
            "speedup": median(gains),
            "postcard_x": round(post_gain, 4) if post_gain is not None else "",
            "min_x": round(float(min(gains)), 4),
            "p95_x": round(float(median(tails)), 4),
            "runs_ge10": sum(x >= 10 for x in gains),
            "p95_ge10": sum(x >= 10 for x in tails),
            **extra,
        }


def run(folder, runs, workload, offline):
    name = {
        "--approval": "serializer-pages",
        "--transport": "serializer-pages",
        "--validation": "serializer-index",
        "--columns": "serializer-index",
        "--single": "serializer-single",
        "--index": "serializer-index",
        "--pages": "serializer-pages",
        "--revisions": "serializer-pages",
        "--exclusive": "serializer-pages",
    }.get(workload, "serializer-bench")
    cargo = [
        "cargo",
        "build",
        "--release",
        "--locked",
        "-p",
        "serializer-bench",
        "--bin",
        name,
    ]
    if offline:
        cargo.append("--offline")
    env = os.environ.copy()
    env.setdefault("CARGO_BUILD_JOBS", "1")
    subprocess.run(cargo, cwd=ROOT, env=env, check=True)
    meta = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
        cwd=ROOT,
    )
    target = Path(json.loads(meta)["target_directory"])
    binary = target / "release" / (name + (".exe" if os.name == "nt" else ""))
    samples = folder / "samples.csv.gz"
    with (
        samples.open("xb") as compressed,
        gzip.GzipFile(filename="", mode="wb", fileobj=compressed, mtime=0) as raw,
        io.TextIOWrapper(raw, encoding="ascii", newline="") as archive,
    ):
        for run_id in range(1, runs + 1):
            command = [binary, "--raw"]
            if workload and workload not in ("--single", "--index", "--pages"):
                command.append(workload)
            text = subprocess.check_output(
                command,
                env={**os.environ, "SERIALIZER_TRIAL": str(run_id)},
                text=True,
                cwd=ROOT,
            )
            head, body = text.split("\n", 1)
            if run_id == 1:
                archive.write(head + "\n")
            archive.write(body)
            print("Completed run", run_id, "of", runs, flush=True)
    return samples


def csv_text(rows):
    out = io.StringIO()
    writer = csv.DictWriter(out, fieldnames=rows[0], lineterminator="\n")
    writer.writeheader()
    writer.writerows({**r, "speedup": round(float(r["speedup"]), 4)} for r in rows)
    return out.getvalue()


def verified_study(folder, *, seen=None):
    times = process_times(
        folder / "samples.csv.gz",
        seen=set() if seen is None else seen,
        allow_legacy=True,
    )
    rows = list(summarize_times(times))
    if csv_text(rows) != (folder / "summary.csv").read_text(encoding="ascii"):
        raise ValueError("summary disagrees with samples")
    return rows, times


def verified(folder, *, seen=None):
    return verified_study(folder, seen=seen)[0]


def compare(first, second):
    """Count paired outcomes against JSON before rounding ratios for display."""

    def by_case(rows):
        return {
            (r["ownership"], r["rows"], r["operation"], r["codec"]): r for r in rows
        }

    a, b = by_case(first), by_case(second)
    if a.keys() != b.keys():
        raise ValueError("different cases in the two studies")
    totals = defaultdict(lambda: [0, 0, 0, 0])
    for key, left in a.items():
        right = b[key]
        model, size, operation, codec = key
        if left["runs"] != right["runs"]:
            raise ValueError("different trial counts in the two studies")
        if left["bytes"] != right["bytes"]:
            raise ValueError("different payload sizes in the two studies")
        if codec in CONTROLS:
            continue
        group = model if model in ("update", "index", "validation") else "codec"
        if model in (
            "pages",
            "revisions",
            "exclusive",
            "transport",
            "columns",
            "approval",
        ):
            group = model + "_" + operation.split("_")[0]
        if operation.startswith(("direct_", "vector_")):
            group = operation.split("_")[0]
        pair = (left, right)
        for bucket in (size, "all"):
            line = totals[group, bucket]
            line[0] += 1
            line[1] += all(x["speedup"] >= 10 for x in pair)
            line[2] += all(x["runs_ge10"] == x["runs"] for x in pair)
            line[3] += all(x["p95_ge10"] == x["runs"] for x in pair)
    return {key: tuple(values) for key, values in totals.items()}


def print_comparison(first, second):
    seen = set()
    counts = compare(verified(first, seen=seen), verified(second, seen=seen))
    print("group,rows,cases,both_medians_ge10,all_run_medians_ge10,all_run_p95_ge10")
    for group in (
        "codec",
        "update",
        "direct",
        "vector",
        "index",
        "validation",
        "columns_rows",
        "columns_ready",
        "transport_capture",
        "transport_fresh",
        "transport_send",
        "transport_packet",
        "pages_capture",
        "pages_fresh",
        "pages_select",
        "pages_rebuild",
        "pages_replace",
        "approval_load",
        "approval_write",
        "approval_scan",
        "approval_adjust",
        "revisions_fresh",
        "revisions_select",
        "exclusive_copy",
        "exclusive_mutate",
        "exclusive_staged",
        "exclusive_apply",
    ):
        for size in ("1", "16", "200", "500", "4096", "all"):
            if (group, size) in counts:
                print(group, size, *counts[group, size], sep=",")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=5)
    workload = parser.add_mutually_exclusive_group()
    workload.add_argument(
        "--approval",
        dest="workload",
        action="store_const",
        const="--approval",
        help="Compare known Rust deltas with the same key, authority and total checks",
    )
    workload.add_argument(
        "--transport",
        dest="workload",
        action="store_const",
        const="--transport",
        help="Time one verified TCP loopback delivery including a one-byte reply",
    )
    workload.add_argument(
        "--columns",
        dest="workload",
        action="store_const",
        const="--columns",
        help="Compare writes starting with typed rows or pre-existing typed columns",
    )
    workload.add_argument(
        "--validation",
        dest="workload",
        action="store_const",
        const="--validation",
        help="Check full General frames with and without a prepared row index",
    )
    workload.add_argument(
        "--exclusive",
        dest="workload",
        action="store_const",
        const="--exclusive",
        help="Measure immutable and exclusive edits with equal or changing row widths",
    )
    workload.add_argument(
        "--revisions",
        dest="workload",
        action="store_const",
        const="--revisions",
        help="Write full and sparse change packets from ordinary and prepared records",
    )
    workload.add_argument(
        "--pages",
        dest="workload",
        action="store_const",
        const="--pages",
        help="Compare prepared selections and immutable replacement with fresh and row-indexed controls",
    )
    workload.add_argument(
        "--index",
        dest="workload",
        action="store_const",
        const="--index",
        help="Compare building a row index, decoded storage, scans, point reads and page copies",
    )
    workload.add_argument(
        "--quick", dest="workload", action="store_const", const="--quick"
    )
    workload.add_argument(
        "--single",
        dest="workload",
        action="store_const",
        const="--single",
        help="Compare direct single-record decoding with extracting one row from a vector",
    )
    workload.add_argument(
        "--sweep",
        dest="workload",
        action="store_const",
        const="--sweep",
        help="Compare 59 patterns of changed rows on a 200-row page",
    )
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--output", type=Path)
    read = parser.add_mutually_exclusive_group()
    read.add_argument("--verify", type=Path)
    read.add_argument(
        "--compare",
        type=Path,
        nargs=2,
        metavar=("PRIMARY", "REPEAT"),
        help="Verify two series and count repeated tenfold improvements",
    )
    args = parser.parse_args()
    if args.compare:
        print_comparison(*args.compare)
        return
    if args.verify:
        verified(args.verify)
        print("Measurements verified")
        return
    if not 1 <= args.runs <= 100:
        parser.error("choose between 1 and 100 runs")
    if args.output:
        folder = args.output
        folder.mkdir(parents=True, exist_ok=False)
    else:
        root = ROOT / "target"
        root.mkdir(exist_ok=True)
        folder = Path(tempfile.mkdtemp(dir=root, prefix="timing-"))
    print(folder, flush=True)
    path = run(folder, args.runs, args.workload, args.offline)
    (folder / "summary.csv").write_bytes(
        csv_text(list(summarize(path))).encode("ascii")
    )


if __name__ == "__main__":
    main()
