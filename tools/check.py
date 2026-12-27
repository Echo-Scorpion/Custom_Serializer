"""Local verification. All commands use the caller's Rust toolchain and the lockfile."""

import argparse
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FEATURES = [
    "derive",
    "derive,fixed",
    "derive,columnar",
    "derive,compact",
    "derive,delta",
]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--offline", action="store_true")
    p.add_argument("--jobs", type=int, default=1)
    p.add_argument(
        "--quick", action="store_true", help="Formatting, Rust tests and examples only"
    )
    p.add_argument(
        "--typecheck",
        action="store_true",
        help="Use the installed, pinned TypeScript compiler",
    )
    p.add_argument(
        "--package",
        action="store_true",
        help="Verify both crates and a clean source archive",
    )
    p.add_argument("--package-output", type=Path)
    p.add_argument("--allow-dirty", action="store_true")
    opt = p.parse_args()
    if opt.jobs < 1:
        p.error("positive job count required")
    if opt.quick and (opt.typecheck or opt.package):
        p.error("choose a quick or full check")
    offline = ["--offline"] if opt.offline else []
    env = {
        **os.environ,
        "CARGO_BUILD_JOBS": str(opt.jobs),
        "RUSTDOCFLAGS": "-D warnings",
        "PYTHONDONTWRITEBYTECODE": "1",
    }

    def run(*cmd):
        print("+", " ".join(map(str, cmd)), flush=True)
        subprocess.run(cmd, cwd=ROOT, env=env, check=True)

    def cargo(task, *args):
        run("cargo", task, "--locked", *offline, *args)

    run("cargo", "fmt", "--all", "--check")
    cargo("test", "--workspace", "--all-features")
    cargo("run", "--example", "parts", "--quiet")
    cargo("run", "--example", "workflow", "--quiet")
    if opt.quick:
        return
    cargo(
        "clippy",
        "--workspace",
        "--all-targets",
        "--all-features",
        "--",
        "-D",
        "warnings",
    )
    cargo("clippy", "--lib", "--no-default-features", "--", "-D", "warnings")
    cargo("test", "-p", "custom-serializer", "--no-default-features", "--test", "core")
    for features in FEATURES:
        cargo("check", "--tests", "--no-default-features", "--features", features)
    cargo("doc", "--workspace", "--no-deps", "--all-features")
    run(
        sys.executable,
        "-B",
        "tools/interop.py",
        *offline,
        *(["--typecheck"] if opt.typecheck else []),
    )
    if opt.package:
        output = ["--output", opt.package_output] if opt.package_output else []
        dirty = ["--allow-dirty"] if opt.allow_dirty else []
        run(sys.executable, "-B", "tools/package.py", *offline, *dirty, *output)
        run(sys.executable, "-B", "tools/package.py", "--verify", *output)
    print("All requested checks passed", flush=True)


if __name__ == "__main__":
    main()
