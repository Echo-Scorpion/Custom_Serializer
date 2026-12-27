"""Assemble a portable HTML replay from a checked, isolated pilot consumer."""

import base64
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def module(path):
    source = path.read_bytes().replace(b"\r\n", b"\n")
    return "data:text/javascript;base64," + base64.b64encode(source).decode("ascii")


def write(app, output, env):
    # Type-check the real bundle. This also works with installed ESM and
    # declarations where the source index.ts is absent.
    compiler = ROOT / "bindings/typescript/node_modules/typescript/bin/tsc"
    if not compiler.is_file():
        raise FileNotFoundError(
            "Run npm ci --ignore-scripts --prefix bindings/typescript first"
        )
    lib = app / "lib"
    cmd = [
        "node",
        compiler,
        "--strict",
        "--exactOptionalPropertyTypes",
        "--target",
        "es2022",
        "--module",
        "nodenext",
        "--rootDir",
        ".",
        "--outDir",
        "lib",
        "--newLine",
        "lf",
        "stock.ts",
    ]
    subprocess.run(cmd, cwd=app, env=env, check=True, timeout=120)
    runtime = lib / "index.js"
    if not runtime.is_file():
        runtime = app / "node_modules/custom-serializer-reference/lib/index.js"
    imports = {
        "custom-serializer-reference": module(runtime),
        "inventory": module(lib / "stock.js"),
        "view": module(app / "view.mjs"),
    }
    capture = subprocess.check_output(
        [sys.executable, "-S", "-B", "capture.py"], cwd=app, env=env, timeout=120
    )
    fixture = json.loads(capture)
    source = ROOT / "pilot"
    parts = {
        "/*@@STYLE@@*/": (source / "inventory.css").read_text(encoding="utf8"),
        "@@MAP@@": json.dumps({"imports": imports}, separators=(",", ":")),
        "@@CAPTURE@@": json.dumps(fixture, separators=(",", ":")).replace(
            "<", "\\u003c"
        ),
        "@@APP@@": (source / "inventory.mjs").read_text(encoding="utf8"),
    }
    html = (source / "inventory.html").read_text(encoding="utf8")
    for key, data in parts.items():
        if html.count(key) != 1 or "</script" in data.lower():
            raise ValueError(f"unexpected demo markup for {key}")
        html = html.replace(key, data)
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("xb") as dest:
        dest.write(html.encode("utf8"))
    print(f"Built offline replay {output.name}", flush=True)
