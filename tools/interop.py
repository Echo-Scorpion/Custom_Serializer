"""Compare the Rust emitter to frozen bytes, then run both independent clients."""

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--offline", action="store_true")
    p.add_argument(
        "--typecheck",
        action="store_true",
        help="Requires npm ci in bindings/typescript",
    )
    args = p.parse_args()
    if not __debug__:
        p.error("Run Python with assertions enabled")
    env = {**os.environ, "PYTHONDONTWRITEBYTECODE": "1", "PYTHONUTF8": "1"}
    cmd = ["cargo", "run", "--locked", "--quiet", "--example", "vectors"]
    if args.offline:
        cmd.append("--offline")
    expected = (ROOT / "vectors/v1.txt").read_text(encoding="ascii").splitlines()
    rust = subprocess.check_output(cmd, cwd=ROOT, text=True, env=env).splitlines()
    if rust != expected:
        raise SystemExit(
            "Wire compatibility check failed. Inspect the format change before editing vectors."
        )
    print("Rust matches the frozen vectors", flush=True)
    subprocess.run(
        [sys.executable, "-B", "bindings/python/test_vectors.py"],
        cwd=ROOT,
        env=env,
        check=True,
    )
    ts = ROOT / "bindings/typescript"
    subprocess.run(["node", "test.mjs"], cwd=ts, check=True)
    if args.typecheck:
        npm = shutil.which("npm.cmd" if os.name == "nt" else "npm")
        if not npm:
            raise SystemExit("npm is required for --typecheck")
        subprocess.run([npm, "run", "check"], cwd=ts, check=True)


if __name__ == "__main__":
    main()
