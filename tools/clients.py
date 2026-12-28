"""Run the generated clients in a separate application, using only synthetic frames."""

import argparse
import io
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def messages(stress):
    frames = dict(
        pair.split()
        for pair in (ROOT / "vectors/v1.txt").read_text(encoding="ascii").splitlines()
    )
    for name in ("Delta", "General", "Fixed", "Columnar", "Compact"):
        frame = bytes.fromhex(frames[name])
        if name != "Delta":
            frame = struct.pack("<4sQQ", b"CSS1", 915, 20) + frame
        yield name, frame, True
        yield f"{name} trailing", frame + b"\0", False
        for i, value in enumerate(frame):
            yield f"{name} cut {i}", frame[:i], False
            for bit in range(8) if stress else (0, 7):
                changed = bytearray(frame)
                changed[i] = value ^ (1 << bit)
                yield f"{name} byte {i} bit {bit}", bytes(changed), None


def stage_portable(app):
    """Make an isolated source consumer with a local TypeScript self-reference."""
    shutil.copyfile(
        ROOT / "bindings/python/custom_serializer/__init__.py",
        app / "custom_serializer.py",
    )
    shutil.copyfile(ROOT / "bindings/typescript/index.ts", app / "index.ts")
    package = {
        "name": "custom-serializer-reference",
        "type": "module",
        "exports": "./index.ts",
    }
    (app / "package.json").write_text(json.dumps(package), encoding="ascii")


def run_consumers(
    app, *, typecheck=False, offline=False, stress=False, installed=False
):
    if not __debug__:
        raise ValueError("run with Python assertions enabled")
    cmd = [
        "cargo",
        "run",
        "--quiet",
        "--locked",
        "--example",
        "vectors",
        "--features",
        "bindings",
    ]
    if offline:
        cmd.append("--offline")
    cmd.append("--")
    env = dict(os.environ, PYTHONUTF8="1", PYTHONDONTWRITEBYTECODE="1")
    env.pop("PYTHONPATH", None)
    env.setdefault("CARGO_BUILD_JOBS", "1")
    for filename, mode in (
        ("entry.py", "--python"),
        ("entry.ts", "--typescript"),
        ("line.ts", "--typescript-line"),
    ):
        source = subprocess.check_output([*cmd, mode], cwd=ROOT, env=env)
        (app / filename).write_bytes(source)
    shutil.copyfile(ROOT / "vectors/v1.txt", app / "v1.txt")
    for name in ("consumer.py", "consumer.mjs"):
        shutil.copyfile(ROOT / "bindings/tests" / name, app / name)
    if not installed:
        stage_portable(app)
    else:
        (app / "package.json").write_text('{"type":"module"}', encoding="ascii")
    if typecheck:
        shutil.copyfile(ROOT / "bindings/tests/shapes.ts", app / "shapes.ts")
        compiler = ROOT / "bindings/typescript/node_modules/typescript/bin/tsc"
        subprocess.run(
            [
                "node",
                compiler,
                "--noEmit",
                "--strict",
                "--exactOptionalPropertyTypes",
                "--target",
                "es2022",
                "--module",
                "nodenext",
                "--allowImportingTsExtensions",
                "entry.ts",
                "shapes.ts",
            ],
            cwd=app,
            env=env,
            check=True,
        )
    cases = list(messages(stress))
    wire = b"".join(struct.pack("<I", len(data)) + data for _, data, _ in cases)
    commands = {
        "Python": ([sys.executable, "-X", "utf8", "-B", "-S", "consumer.py"], app),
        "TypeScript": (["node", "consumer.mjs"], app),
        "Rust": ([*cmd, "--updates"], ROOT),
    }
    # The Python producer writes columns and prepared selections for the other readers.
    readers = {
        name: io.BytesIO(subprocess.check_output(args, input=wire, cwd=folder, env=env))
        for name, (args, folder) in commands.items()
    }
    columns = (app / "columns.bin").read_bytes()
    # Rust's corpus reader checks decoding, iteration and exact re-encoding.
    verdict = subprocess.check_output(
        [*cmd, "--corpus"],
        cwd=ROOT,
        env=env,
        input=struct.pack("<I", len(columns)) + columns,
    )
    if verdict.strip() != b"1":
        raise ValueError("Rust rejected the packed column fixture")
    accepted = 0
    for label, _, required in cases:
        results = []
        for name, stream in readers.items():
            prefix = stream.read(4)
            if len(prefix) != 4:
                raise ValueError(f"{name} missing verdict at {label}")
            size = int.from_bytes(prefix, "little")
            data = stream.read(size)
            if len(data) != size or size > 8192:
                raise ValueError(f"invalid response from {name} at {label}")
            results.append(data)
        if len(set(results)) != 1 or (
            required is not None and required != bool(results[0])
        ):
            raise ValueError(f"update disagreement at {label}")
        accepted += bool(results[0])
    if any(stream.read(1) for stream in readers.values()):
        raise ValueError("unexpected extra verdicts")
    print(
        f"Generated clients and Rust agreed on {len(cases):,} updates, including {accepted:,} identical final snapshots"
    )


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--offline", action="store_true")
    p.add_argument("--typecheck", action="store_true")
    p.add_argument("--stress", action="store_true")
    opt = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="typed-consumer-") as work:
        run_consumers(Path(work), **vars(opt))


if __name__ == "__main__":
    main()
