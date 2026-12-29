"""Rehearse a private distribution, with no upload or registry access for publishing."""

import argparse
import os
import subprocess
import sys
from pathlib import Path

if __package__:
    from . import candidate, package
else:
    import candidate
    import package


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument(
        "--output", type=Path, required=True, help="New directory for this build"
    )
    p.add_argument(
        "--native",
        action="store_true",
        help="Also build this interpreter's PyO3 extension",
    )
    p.add_argument("--offline", action="store_true")
    p.add_argument(
        "--browser",
        choices=["msedge", "chrome"],
        help="Run an installed browser headlessly and offline",
    )
    p.add_argument(
        "--fast-json",
        action="store_true",
        help="Also test installed orjson and msgspec",
    )
    p.add_argument("--stress", action="store_true")
    p.add_argument(
        "--clients-only",
        action="store_true",
        help="Test the clients and demo without assembling a source release",
    )
    p.add_argument("--tag", help="Check an existing release tag's version")
    p.add_argument(
        "--allow-dirty", action="store_true", help="Local package rehearsal only"
    )
    opt = p.parse_args()
    if opt.tag and (
        opt.allow_dirty or opt.clients_only or opt.tag != "v" + package.VERSION
    ):
        p.error("tagged builds require a matching version and a full clean build")
    output = opt.output.resolve()
    if output.exists():
        p.error("choose a new output directory")
    if not (opt.clients_only or opt.allow_dirty):
        package.require_clean_source()
    output.mkdir(parents=True)
    os.environ.setdefault("CARGO_BUILD_JOBS", "1")
    os.environ["PYTHONDONTWRITEBYTECODE"] = "1"
    offline = ["--offline"] if opt.offline else []
    native = ["--native"] if opt.native else []
    clients = output / "clients"
    demo = output / "inventory.html"
    smoke = output / "smoke"
    grouped = output / "batch-smoke"
    forwarded = output / "forward-smoke"
    columns = output / "columns-smoke"
    refreshed = output / "refresh-smoke"
    source = output / "source"

    def run(*command):
        print("+", " ".join(str(s) for s in command), flush=True)
        subprocess.run(command, cwd=package.ROOT, check=True)

    def tool(name, *args):
        run(sys.executable, "-B", f"tools/{name}.py", *args)

    tool(
        "client_packages",
        *offline,
        *native,
        "--output",
        clients,
        *(["--stress"] if opt.stress else []),
    )
    tool(
        "pilot",
        *offline,
        *native,
        "--packages",
        clients,
        "--demo",
        demo,
        "--runs",
        "1",
        "--samples",
        "3",
        "--output",
        smoke,
        "--batch-output",
        grouped,
        "--forward-output",
        forwarded,
        "--columns-output",
        columns,
        "--refresh-output",
        refreshed,
        *(["--fast-json"] if opt.fast_json else []),
        *([] if opt.tag else ["--debug"]),
    )
    tool("pilot", "--verify", smoke)
    tool("pilot", "--verify", grouped)
    tool("pilot", "--verify", forwarded)
    tool("pilot", "--verify", columns)
    tool("pilot", "--verify", refreshed)
    if opt.browser:
        run("node", "bindings/typescript/browser.mjs", demo, opt.browser)
    if opt.clients_only:
        return
    tool(
        "package",
        *offline,
        "--output",
        source,
        *(["--allow-dirty"] if opt.allow_dirty else []),
        *(["--tag", opt.tag] if opt.tag else []),
        *(["--reproduce-native", clients] if opt.tag and opt.native else []),
    )
    tool("package", "--verify", "--output", source)
    candidate.assemble(source, clients, demo, output / "candidate", opt.native)


if __name__ == "__main__":
    main()
