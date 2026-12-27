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
        yield "scan", rows, "quantity", "json"
        yield "scan", rows, "quantity", "columnar"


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
            if batch != expected_batch or int(row["bytes"]) <= 0:
                raise ValueError("bad batch or byte count")
            if sizes.setdefault(key, int(row["bytes"])) != int(row["bytes"]):
                raise ValueError("payload size changed")
            data[key][trial].append(ns / batch)
    if not data:
        raise ValueError("empty data")
    counts = {key[1] for key in data}
    quick = counts == {"200"}
    if (not quick and counts != {"1", "16", "200", "4096"}) or set(data) != set(
        expected_cases(counts)
    ):
        raise ValueError("missing or unexpected case")
    for key, trials in data.items():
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
            "speedup": round(median(gains), 4),
            "postcard_x": round(post_gain, 4) if post_gain is not None else "",
            "min_x": round(min(gains), 4),
            "p95_x": round(median(tails), 4),
            "runs_ge10": sum(x >= 10 for x in gains),
            "p95_ge10": sum(x >= 10 for x in tails),
        }


def run(folder, runs, quick, offline):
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
            command = [binary, "--raw"] + (["--quick"] if quick else [])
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


def report(archive):
    rows = list(summarize(archive))
    out = io.StringIO()
    writer = csv.DictWriter(out, fieldnames=rows[0], lineterminator="\n")
    writer.writeheader()
    writer.writerows(rows)
    return out.getvalue()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--quick", action="store_true")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--verify", type=Path)
    args = parser.parse_args()
    if args.verify:
        output = report(args.verify / "samples.csv.gz")
        if output != (args.verify / "summary.csv").read_text(encoding="ascii"):
            raise ValueError("summary disagrees with samples")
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
    path = run(folder, args.runs, args.quick, args.offline)
    (folder / "summary.csv").write_bytes(report(path).encode("ascii"))


if __name__ == "__main__":
    main()
