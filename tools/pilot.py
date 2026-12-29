"""Run a bounded synthetic inventory pilot over local, persistent pipes."""

import argparse
import gzip
import importlib.metadata
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

if __package__:
    from . import (
        batch_results,
        client_packages,
        clients,
        demo,
        pilot_protocol,
        pilot_results,
    )
else:
    import batch_results
    import client_packages
    import clients
    import demo
    import pilot_protocol
    import pilot_results

ROOT = Path(__file__).resolve().parents[1]
INPUTS = (
    "producer.py",
    "test_source.py",
    "capture.py",
    "json.mjs",
    "ranges.mjs",
    "batch.mjs",
    "sampling.mjs",
    "transport.mjs",
    "check.mjs",
    "bench.mjs",
    "view.mjs",
)


def build_relay(debug, offline):
    command = [
        "cargo",
        "build",
        "--locked",
        "--example",
        "inventory",
        "--features",
        "bindings",
        "--message-format=json-render-diagnostics",
    ]
    if not debug:
        command.append("--release")
    if offline:
        command.append("--offline")
    output = subprocess.check_output(command, cwd=ROOT)
    for raw in output.splitlines():
        entry = json.loads(raw)
        if entry.get("executable") and entry["target"]["name"] == "inventory":
            return Path(entry["executable"]).resolve()
    raise RuntimeError("no inventory executable produced")


def prepare(app, relay, packages, native):
    if packages is not None:
        stage = packages.resolve()
        client_packages.verify_files(stage, native)
        client_packages.install(stage, app)
    else:
        app.mkdir()
        clients.stage_portable(app)
    pilot_protocol.stage(app)
    for name in INPUTS:
        shutil.copyfile(ROOT / "pilot" / name, app / name)
    for mode, suffix in (("python", "py"), ("typescript", "ts")):
        (app / f"stock.{suffix}").write_bytes(subprocess.check_output([relay, mode]))


def check(app, relay, env):
    subprocess.run(
        [sys.executable, "-B", "-S", "-X", "utf8", "test_source.py"],
        cwd=app,
        env=env,
        check=True,
    )
    subprocess.run(
        ["node", "check.mjs", relay, sys.executable],
        cwd=app,
        env=env,
        check=True,
        timeout=90,
    )


def writer_inputs(app, relay, env, packages, mode):
    study = pilot_results.WRITERS[mode]
    names = study.inputs(packages is not None)
    for name in (mode + ".py", mode + ".mjs", *study.helpers):
        shutil.copyfile(ROOT / "pilot" / name, app / name)
    if "key.py" in names:
        for language, suffix in (("python", "py"), ("typescript", "ts")):
            (app / f"key.{suffix}").write_bytes(
                subprocess.check_output([relay, "key-" + language])
            )
    subprocess.run(
        [sys.executable, "-B", "-S", mode + ".py", "fixture"],
        cwd=app,
        env=env,
        check=True,
    )
    return {name: pilot_results.checksum(app / name) for name in names}


def measure(app, relay, env, opt, output, *, mode):
    design = dict(
        runs=opt.runs, samples=opt.samples, native=opt.native, fast=opt.fast_json
    )
    writer = pilot_results.WRITERS.get(mode)
    study = (
        writer.results
        if writer
        else batch_results
        if mode == "batch"
        else pilot_results
    )
    program = "bench.mjs" if mode == "inventory" else mode + ".mjs"
    routes = writer.routes if writer else study.routes
    plan = dict(
        scenarios=study.scenarios(),
        routes=routes(opt.native, opt.fast_json),
        samples=opt.samples,
        warmups=4,
    )
    if mode == "refresh":
        plan["python_receivers"] = study.python_receivers(plan["routes"])
    if writer and writer.javascript:
        plan["javascript"] = writer.javascript
    (app / "plan.json").write_text(json.dumps(plan), encoding="ascii")
    extra = {}
    if opt.fast_json:
        for name in ("orjson", "msgspec"):
            extra[name] = importlib.metadata.version(name)
    info = dict(
        version=client_packages.VERSION,
        design=design,
        warmups=plan["warmups"],
        platform=platform.system(),
        arch=platform.machine(),
        python=platform.python_version(),
        node=subprocess.check_output(["node", "--version"], text=True).strip(),
        rustc=subprocess.check_output(["rustc", "--version"], text=True).strip(),
        profile="debug" if opt.debug else "release",
        packages=opt.packages is not None,
        clients=pilot_results.checksum(opt.packages / "SHA256SUMS")
        if opt.packages
        else None,
        extra=extra,
    )
    if mode != "inventory":
        info["study"] = writer.version if writer else mode
    if writer:
        info["inputs"] = writer_inputs(app, relay, env, opt.packages, mode)
    staged = app.parent / mode
    staged.mkdir()
    with (
        (staged / "samples.csv.gz").open("wb") as raw,
        gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as samples,
    ):
        header = pilot_results.writer_header(writer.version) if writer else study.HEADER
        samples.write((",".join(header) + "\n").encode("ascii"))
        for run in range(1, opt.runs + 1):
            commands = [["node", program, relay, sys.executable, str(run)]]
            if writer:
                commands.append(
                    [
                        sys.executable,
                        "-B",
                        *([] if opt.fast_json else ["-S"]),
                        mode + ".py",
                        str(run),
                    ]
                )
                if run % 2:
                    commands.reverse()
            n = 0
            for command in commands:
                data = subprocess.check_output(command, cwd=app, env=env, timeout=3600)
                samples.write(data)
                n += data.count(b"\n")
            print(
                f"Measured {run}/{opt.runs} processes with {n:,} verified samples",
                flush=True,
            )
    info["sample_sha256"] = pilot_results.checksum(staged / "samples.csv.gz")
    (staged / "study.json").write_bytes(
        (json.dumps(info, indent=2) + "\n").encode("utf8")
    )
    with gzip.open(
        staged / "samples.csv.gz", "rt", encoding="ascii", newline=""
    ) as saved:
        summary = pilot_results.analyze(saved, info)
    (staged / "summary.csv").write_bytes(pilot_results.summary_bytes(summary))
    pilot_results.verify(staged)
    shutil.copytree(staged, output)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument(
        "--debug", action="store_true", help="Faster build for correctness checks"
    )
    p.add_argument("--offline", action="store_true")
    p.add_argument(
        "--packages", type=Path, help="Use a verified client package directory"
    )
    p.add_argument(
        "--native", action="store_true", help="Require the native Python codec"
    )
    p.add_argument(
        "--fast-json", action="store_true", help="Also measure orjson and msgspec"
    )
    p.add_argument("--runs", type=int, default=10)
    p.add_argument("--samples", type=int, default=51)
    p.add_argument(
        "--batch-output",
        type=Path,
        help="Compare serial and grouped range requests in a new directory",
    )
    p.add_argument(
        "--forward-output",
        type=Path,
        help="Measure checked row operations and reuse in Python and TypeScript",
    )
    p.add_argument(
        "--columns-output",
        type=Path,
        help="Compare Python and TypeScript writers from rows and packed buffers",
    )
    p.add_argument(
        "--refresh-output",
        type=Path,
        help="Compare whole-page and incremental approval of the same stock changes",
    )
    p.add_argument(
        "--demo",
        type=Path,
        help="Export a standalone offline HTML replay to a new file",
    )
    group = p.add_mutually_exclusive_group()
    group.add_argument(
        "--compare",
        type=Path,
        nargs=2,
        help="Verify two comparable inventory studies and count repeated gains",
    )
    group.add_argument(
        "--output", type=Path, help="Measure after the checks into a new directory"
    )
    group.add_argument(
        "--verify", type=Path, help="Recompute an existing study without building"
    )
    opt = p.parse_args()
    outputs = {
        "inventory": opt.output,
        "batch": opt.batch_output,
        "forward": opt.forward_output,
        "columns": opt.columns_output,
        "refresh": opt.refresh_output,
    }
    if opt.verify or opt.compare:
        if opt.demo or any(outputs.values()):
            p.error("choose either verification or a new pilot run")
        if opt.verify:
            pilot_results.verify(opt.verify)
        else:
            pilot_results.compare(*opt.compare)
        return
    if opt.demo and (opt.demo.suffix.lower() != ".html" or opt.demo.exists()):
        p.error("--demo requires a new .html file")
    if not 1 <= opt.runs <= 20 or not 1 <= opt.samples <= 1001:
        p.error("use 1..20 runs and 1..1001 samples")
    destinations = [p.resolve() for p in (*outputs.values(), opt.demo) if p]
    for i, path in enumerate(destinations):
        if path.exists() or any(
            path.is_relative_to(other) or other.is_relative_to(path)
            for other in destinations[:i]
        ):
            p.error("choose separate, new paths for each output")
    if opt.native and not opt.packages:
        p.error("--native requires --packages")
    if opt.fast_json and not any(outputs.values()):
        p.error("--fast-json requires measurements")
    os.environ.setdefault("CARGO_BUILD_JOBS", "1")
    relay = build_relay(opt.debug, opt.offline)
    env = {
        **os.environ,
        "PILOT_RELAY": str(relay),
        "PILOT_BACKEND": "native" if opt.native else "portable",
        "PYTHONDONTWRITEBYTECODE": "1",
        "PYTHONUTF8": "1",
        "PYTHONNOUSERSITE": "1",
    }
    env.pop("PYTHONPATH", None)
    env.pop("PILOT_EXTRA_JSON", None)
    with tempfile.TemporaryDirectory(prefix="stock-consumer-") as folder:
        app = Path(folder) / "app"
        prepare(app, relay, opt.packages, opt.native)
        check(app, relay, env)
        if opt.demo:
            demo.write(app, opt.demo, env)
        if opt.fast_json:
            env["PILOT_EXTRA_JSON"] = "1"
        for mode, destination in outputs.items():
            if destination:
                measure(app, relay, env, opt, destination.resolve(), mode=mode)


if __name__ == "__main__":
    main()
