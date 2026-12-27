"""Compare the Rust emitter to frozen bytes, then run both independent clients."""

import argparse
import os
import shutil
import subprocess
import sys
from itertools import islice
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def corpus(expected, *, all_bits=False):
    # Deterministic single-bit changes, cuts and surplus bytes. Derive the
    # verdict independently in each implementation, including re-encoding.
    for line in expected:
        name, data = line.split()
        if name == "Delta":
            continue
        original = bytes.fromhex(data)
        if not all_bits:
            yield name, original, True
            yield f"{name} trailing", original + b"\0", False
        for pos in range(len(original)):
            if not all_bits:
                yield f"{name} cut {pos}", original[:pos], False
            for bit in range(8) if all_bits else (0, 7):
                changed = bytearray(original)
                changed[pos] ^= 1 << bit
                yield f"{name} byte {pos} bit {bit}", bytes(changed), False


def supplemental(expected, batches=3000):
    sys.path.insert(0, str(ROOT / "bindings/python"))
    try:
        from stress_vectors import generated
    finally:
        sys.path.pop(0)
    yield from corpus(expected, all_bits=True)
    yield from generated(batches)


def compare_cases(cases, rust_command, env):
    wire = b"".join(len(b).to_bytes(4, "little") + b for _, b, _ in cases)

    def run(*cmd):
        result = subprocess.check_output(cmd, cwd=ROOT, input=wire, env=env).strip()
        if len(result) != len(cases) or not set(result) <= set(b"01"):
            raise ValueError(f"unexpected corpus response from {cmd[0]}")
        return result

    rust = run(*rust_command, "--", "--corpus")
    python = run(sys.executable, "-B", "bindings/python/test_vectors.py", "--corpus")
    ts = run("node", "bindings/typescript/test.mjs", "--corpus")
    for (label, _, must_accept), r, p, t in zip(cases, rust, python, ts, strict=True):
        if not r == p == t:
            raise ValueError(
                f"wire disagreement on {label}, Rust {chr(r)}, Python {chr(p)}, TypeScript {chr(t)}"
            )
        if must_accept and r != ord("1"):
            raise ValueError(f"all readers rejected the original {label}")
    return rust.count(b"1")


def cross_check(inputs, rust_command, env):
    total = accepted = 0
    # Bound input size even when adding tens of thousands of mutations.
    while batch := list(islice(inputs, 9500)):
        accepted += compare_cases(batch, rust_command, env)
        total += len(batch)
    if not 0 < accepted < total:
        raise ValueError("expected a mix of valid and invalid inputs")
    print(
        f"All three readers agree on {total} cases ({accepted} canonical)",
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
    p.add_argument(
        "--stress",
        action="store_true",
        help="Check every bit of the frozen frames and generated records with mutations",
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
    subprocess.run(
        [sys.executable, "-B", "bindings/python/test_clients.py"],
        cwd=ROOT,
        env=env,
        check=True,
    )
    ts = ROOT / "bindings/typescript"
    subprocess.run(["node", "test.mjs"], cwd=ts, check=True)
    subprocess.run(["node", "client.mjs"], cwd=ts, check=True)
    subprocess.run(
        [
            sys.executable,
            "-B",
            "tools/clients.py",
            *(["--offline"] if args.offline else []),
            *(["--stress"] if args.stress else []),
            *(["--typecheck"] if args.typecheck else []),
        ],
        cwd=ROOT,
        env=env,
        check=True,
    )
    cross_check(corpus(expected), cmd, env)
    if args.stress:
        cross_check(supplemental(expected), cmd, env)
    if args.typecheck:
        npm = shutil.which("npm.cmd" if os.name == "nt" else "npm")
        if not npm:
            raise SystemExit("npm is required for --typecheck")
        subprocess.run([npm, "run", "check"], cwd=ts, check=True)


if __name__ == "__main__":
    main()
