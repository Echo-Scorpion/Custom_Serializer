"""Local verification. All commands use the caller's Rust toolchain and the lockfile."""

import argparse
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FEATURES = [
    "derive",
    "serde",
    "derive,serde",
    "derive,fixed",
    "derive,columnar",
    "derive,compact",
    "derive,delta",
    "derive,bindings",
    "bindings,delta",
    "bindings,columnar",
]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--offline", action="store_true")
    p.add_argument(
        "--matrix-only",
        action="store_true",
        help="Check optional dependencies and minimal builds only",
    )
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
    p.add_argument(
        "--stress",
        action="store_true",
        help="Include generated records and expanded cross-language mutation tests",
    )
    opt = p.parse_args()
    if opt.jobs < 1:
        p.error("positive job count required")
    if opt.matrix_only and (opt.quick or opt.typecheck or opt.stress or opt.package):
        p.error("--matrix-only runs the feature matrix as a standalone check")
    if opt.quick and (opt.typecheck or opt.stress or opt.package):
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

    def matrix():
        cargo(
            "test", "-p", "custom-serializer", "--no-default-features", "--test", "core"
        )
        for features in FEATURES:
            cargo(
                "check",
                "-p",
                "custom-serializer",
                "--tests",
                "--no-default-features",
                "--features",
                features,
            )
        for feature in ("fixed", "columnar", "compact", "delta", "bindings"):
            cargo(
                "check",
                "-p",
                "custom-serializer",
                "--lib",
                "--no-default-features",
                "--features",
                feature,
            )

    if opt.matrix_only:
        matrix()
        return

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
    matrix()
    cargo("doc", "--workspace", "--no-deps", "--all-features")
    run(sys.executable, "-B", "-m", "unittest", "tools.test_tools")
    run(
        sys.executable,
        "-B",
        "tools/interop.py",
        *offline,
        *(["--typecheck"] if opt.typecheck else []),
        *(["--stress"] if opt.stress else []),
    )
    if opt.package:
        output = ["--output", opt.package_output] if opt.package_output else []
        dirty = ["--allow-dirty"] if opt.allow_dirty else []
        run(sys.executable, "-B", "tools/package.py", *offline, *dirty, *output)
        run(sys.executable, "-B", "tools/package.py", "--verify", *output)
    print("All requested checks passed", flush=True)


if __name__ == "__main__":
    main()
