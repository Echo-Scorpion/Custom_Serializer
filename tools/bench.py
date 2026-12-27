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
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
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


def expected_cases(sizes):
    codecs = ("json", "postcard", "general", "compact", "columnar", "fixed")
    for rows in sizes:
        for codec in codecs:
            for ownership in ("borrow", "owned", "inline"):
                for operation in ("write", "reuse", "read", "refresh"):
                    yield ownership, rows, operation, codec
            yield "borrow", rows, "convert_write", codec
            if codec != "columnar":
                yield "borrow", rows, "stream_write", codec
        yield "borrow", rows, "write", "copy_frame"
        yield "owned", rows, "read", "clone_rows"
        yield "scan", rows, "quantity", "json"
        yield "scan", rows, "quantity", "columnar"
        for action in ("unchanged", "one_changed", "all_changed"):
            if action == "all_changed" and rows == "1":
                continue
            for codec in TRANSFERS:
                yield "update", rows, action, codec


def load_samples(path):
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
            expected_batch = {"1": 96, "16": 8}.get(key[1], 1)
            length = int(row["bytes"])
            if batch != expected_batch or (
                length != 0 if key[3] == "clone_rows" else length <= 0
            ):
                raise ValueError("bad batch or byte count")
            if sizes.setdefault(key, int(row["bytes"])) != int(row["bytes"]):
                raise ValueError("payload size changed")
            data[key][trial].append(ns / batch)
    if not data:
        raise ValueError("empty data")
    counts = {key[1] for key in data}
    sweep = all(key[0] == "update" for key in data)
    quick = counts == {"200"} and not sweep
    if counts not in ({"200"}, {"1", "16", "200", "4096"}):
        raise ValueError("unexpected page sizes")
    if set(data) != set(sweep_cases() if sweep else expected_cases(counts)):
        raise ValueError("missing or unexpected case")
    for key, trials in data.items():
        if key[3] == "copy_frame" and sizes[key] != sizes[(*key[:3], "general")]:
            raise ValueError("copy control does not match frame size")
        if key[3] in ("known_delta", "delta_reuse", "known_delta_reuse"):
            if sizes[key] != sizes[(*key[:3], "delta")]:
                raise ValueError("delta size differs between equivalent strategies")
        if key[3] == "capped":
            count = int(key[1])
            if sweep:
                changes = int(key[2].split("_")[1])
            else:
                changes = {"unchanged": 0, "one_changed": 1, "all_changed": count}[
                    key[2]
                ]
            selected = "delta" if changes <= count // 8 else "general"
            if sizes[key] != sizes[(*key[:3], selected)]:
                raise ValueError("capped strategy selected an unexpected payload size")
        expected = 11 if quick else (51 if key[1] == "4096" else 101)
        if any(len(s) != expected for s in trials.values()):
            raise ValueError("incomplete sample series")
    return data, sizes


def summarize(path):
    data, sizes = load_samples(path)
    trials = set(next(iter(data.values())))
    if trials != set(range(1, len(trials) + 1)):
        raise ValueError("missing run")

    def p95(seq):
        return sorted(seq)[math.ceil(len(seq) * 0.95) - 1]

    median = statistics.median
    for key, series in data.items():
        control = data.get((*key[:3], "json"))
        if not control or set(control) != trials or set(series) != trials:
            raise ValueError("unpaired series")
        if any(len(series[t]) != len(control[t]) for t in trials):
            raise ValueError("unbalanced samples")
        gains = [median(control[t]) / median(series[t]) for t in trials]
        tails = [p95(control[t]) / p95(series[t]) for t in trials]
        post = data.get((*key[:3], "postcard"))
        post_gain = (
            median(median(post[t]) / median(series[t]) for t in trials)
            if post
            else None
        )
        yield {
            "ownership": key[0],
            "rows": key[1],
            "operation": key[2],
            "codec": key[3],
            "bytes": sizes[key],
            "runs": len(trials),
            "median_ns": round(median(median(s) for s in series.values()), 2),
            "p95_ns": round(median(p95(s) for s in series.values()), 2),
            "speedup": median(gains),
            "postcard_x": round(post_gain, 4) if post_gain is not None else "",
            "min_x": round(min(gains), 4),
            "p95_x": round(median(tails), 4),
            "runs_ge10": sum(x >= 10 for x in gains),
            "p95_ge10": sum(x >= 10 for x in tails),
        }


def run(folder, runs, quick, offline, sweep=False):
    cargo = ["cargo", "build", "--release", "--locked", "-p", "serializer-bench"]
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
    binary = (
        target
        / "release"
        / ("serializer-bench.exe" if os.name == "nt" else "serializer-bench")
    )
    samples = folder / "samples.csv.gz"
    with (
        samples.open("xb") as compressed,
        gzip.GzipFile(filename="", mode="wb", fileobj=compressed, mtime=0) as raw,
        io.TextIOWrapper(raw, encoding="ascii", newline="") as archive,
    ):
        for run_id in range(1, runs + 1):
            command = [binary, "--raw"]
            if quick:
                command.append("--quick")
            if sweep:
                command.append("--sweep")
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
    writer.writerows({**r, "speedup": round(r["speedup"], 4)} for r in rows)
    return out.getvalue()


def verified(folder):
    rows = list(summarize(folder / "samples.csv.gz"))
    if csv_text(rows) != (folder / "summary.csv").read_text(encoding="ascii"):
        raise ValueError("summary disagrees with samples")
    return rows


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
        model, size, _, codec = key
        if left["bytes"] != right["bytes"]:
            raise ValueError("different payload sizes in the two studies")
        if codec in ("json", "postcard", "copy_frame", "clone_rows"):
            continue
        group = "update" if model == "update" else "codec"
        pair = (left, right)
        for bucket in (size, "all"):
            line = totals[group, bucket]
            line[0] += 1
            line[1] += all(x["speedup"] >= 10 for x in pair)
            line[2] += all(x["runs_ge10"] == x["runs"] for x in pair)
            line[3] += all(x["p95_ge10"] == x["runs"] for x in pair)
    return {key: tuple(values) for key, values in totals.items()}


def print_comparison(first, second):
    counts = compare(verified(first), verified(second))
    print("group,rows,cases,both_medians_ge10,all_run_medians_ge10,all_run_p95_ge10")
    for group in ("codec", "update"):
        for size in ("1", "16", "200", "4096", "all"):
            if (group, size) in counts:
                print(group, size, *counts[group, size], sep=",")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=5)
    workload = parser.add_mutually_exclusive_group()
    workload.add_argument("--quick", action="store_true")
    workload.add_argument(
        "--sweep",
        action="store_true",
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
    path = run(folder, args.runs, args.quick, args.offline, args.sweep)
    (folder / "summary.csv").write_bytes(
        csv_text(list(summarize(path))).encode("ascii")
    )


if __name__ == "__main__":
    main()
