"""Compare the Rust emitter to frozen bytes, then run both independent clients."""

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def corpus(expected):
    # Deterministic single-bit changes, cuts and surplus bytes. Derive the
    # verdict independently in each implementation, including re-encoding.
    for line in expected:
        name, data = line.split()
        if name == "Delta":
            continue
        original = bytes.fromhex(data)
        yield name, original
        yield f"{name} trailing", original + b"\0"
        for pos in range(len(original)):
            yield f"{name} cut {pos}", original[:pos]
            for bit in (1, 128):
                changed = bytearray(original)
                changed[pos] ^= bit
                yield f"{name} byte {pos} xor {bit}", bytes(changed)


def cross_check(expected, rust_command, env):
    cases = list(corpus(expected))
    wire = b"".join(len(b).to_bytes(4, "little") + b for _, b in cases)

    def run(*cmd):
        result = subprocess.check_output(cmd, cwd=ROOT, input=wire, env=env).strip()
        if len(result) != len(cases) or not set(result) <= set(b"01"):
            raise ValueError(f"unexpected corpus response from {cmd[0]}")
        return result

    rust = run(*rust_command, "--", "--corpus")
    python = run(sys.executable, "-B", "bindings/python/test_vectors.py", "--corpus")
    ts = run("node", "bindings/typescript/test.mjs", "--corpus")
    for (label, _), r, p, t in zip(cases, rust, python, ts, strict=True):
        if not r == p == t:
            raise ValueError(
                f"wire disagreement on {label}, Rust {chr(r)}, Python {chr(p)}, TypeScript {chr(t)}"
            )
    accepted = rust.count(b"1")
    if not 0 < accepted < len(cases):
        raise ValueError("expected a mix of valid and invalid inputs")
    print(
        f"All three readers agree on {len(cases)} cases ({accepted} canonical)",
        flush=True,
    )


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
    env.setdefault("CARGO_BUILD_JOBS", "1")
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
    cross_check(expected, cmd, env)
    if args.typecheck:
        npm = shutil.which("npm.cmd" if os.name == "nt" else "npm")
        if not npm:
            raise SystemExit("npm is required for --typecheck")
        subprocess.run([npm, "run", "check"], cwd=ts, check=True)


if __name__ == "__main__":
    main()
