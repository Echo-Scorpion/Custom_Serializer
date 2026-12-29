"""Build reproducible source bundles and verify both unpacked crates.

No registry write, upload or release is performed by this script.
"""

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile
import zlib
from pathlib import Path

if __package__:
    from . import client_packages
else:
    import client_packages

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target"
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf8"))["workspace"][
    "package"
]["version"]
NAMES = ("custom-serializer-derive", "custom-serializer")
COMPARISONS = (
    ("docs/measurements/primary", "docs/measurements/repeat"),
    ("docs/measurements/sweep-primary", "docs/measurements/sweep-repeat"),
    ("docs/measurements/single-primary", "docs/measurements/single-repeat"),
    ("docs/measurements/index-primary", "docs/measurements/index-repeat"),
    ("docs/measurements/pages-primary", "docs/measurements/pages-repeat"),
)
STUDIES = tuple(study for pair in COMPARISONS for study in pair)
PAGING = ("docs/measurements/batch-primary", "docs/measurements/batch-repeat")
PILOT_COMPARISONS = (
    ("docs/measurements/pilot-primary", "docs/measurements/pilot-repeat"),
    PAGING,
)
PILOTS = tuple(study for pair in PILOT_COMPARISONS for study in pair)
TIMINGS = {study + "/samples.csv.gz" for study in (*STUDIES, *PILOTS)}

# Ship just the source required to build, test, benchmark and use the library.
# Keep local research and unrelated fixtures out of the distribution.
FILES = (
    {
        ".gitattributes",
        ".gitignore",
        ".github/ISSUE_TEMPLATE/compatibility.yml",
        ".github/ISSUE_TEMPLATE/performance.yml",
        ".github/PULL_REQUEST_TEMPLATE.md",
        ".github/workflows/ci.yml",
        ".github/workflows/release.yml",
        "ruff.toml",
        "tools/build-requirements.txt",
        "tools/report.html",
        "Cargo.lock",
        "Cargo.toml",
        "README.md",
        "START-HERE.md",
        "CHANGELOG.md",
        "CODE_OF_CONDUCT.md",
        "CONTRIBUTING.md",
        "SECURITY.md",
        "GLOSSARY.md",
        *client_packages.LICENSE_FILES,
        "docs/adoption.md",
        "docs/api.md",
        "docs/format.md",
        "docs/performance.md",
        "docs/pilot.md",
        "docs/batching.md",
        "docs/development.md",
        "docs/verification.md",
        "bindings/README.md",
        "bindings/tests/consumer.py",
        "bindings/tests/consumer.mjs",
        "bindings/tests/shapes.ts",
        "pilot/bench.mjs",
        "pilot/forward.py",
        "pilot/columns.py",
        "pilot/columns.mjs",
        "pilot/refresh.mjs",
        "pilot/refresh.py",
        "pilot/refresh_controls.py",
        "pilot/writer_checks.py",
        "pilot/writer_checks.mjs",
        "pilot/forward.mjs",
        "pilot/json_rows.py",
        "pilot/batch.mjs",
        "pilot/ranges.mjs",
        "pilot/sampling.mjs",
        "pilot/capture.py",
        "pilot/inventory.html",
        "pilot/inventory.css",
        "pilot/inventory.mjs",
        "pilot/check.mjs",
        "pilot/json.mjs",
        "pilot/producer.py",
        "pilot/test_source.py",
        "pilot/transport.mjs",
        "pilot/view.mjs",
        "vectors/v1.txt",
        "bindings/typescript/package.json",
        "bindings/typescript/package-lock.json",
        "bindings/typescript/tsconfig.json",
        "bindings/typescript/index.ts",
        "bindings/typescript/test.mjs",
        "bindings/typescript/browser.mjs",
        "bindings/typescript/client.mjs",
        "bindings/python/custom_serializer/__init__.py",
        "bindings/python/custom_serializer/py.typed",
        "bindings/python/pyproject.toml",
        "bindings/python/test_native.py",
        "bindings/native/Cargo.toml",
        "bindings/native/Cargo.lock",
        "bindings/native/pyproject.toml",
        "bindings/native/src/lib.rs",
        "bindings/python/test_vectors.py",
        "bindings/python/test_clients.py",
        "bindings/python/stress_vectors.py",
        "benchmarks/Cargo.toml",
        "crates/derive/Cargo.toml",
    }
    | {
        f"{folder}/{name}"
        for folder in (
            "crates/derive",
            "bindings/python",
            "bindings/native",
            "bindings/typescript",
        )
        for name in client_packages.LICENSE_FILES
    }
    | TIMINGS
    | {study + "/summary.csv" for study in (*STUDIES, *PILOTS)}
    | {study + "/study.json" for study in PILOTS}
)
SOURCES = (
    "src/**/*.rs",
    "tests/**/*.rs",
    "examples/**/*.rs",
    "benchmarks/src/**/*.rs",
    "crates/derive/src/**/*.rs",
    "tools/*.py",
    "docs/adr/*.md",
)


def source_list():
    yield from sorted(FILES)
    for pattern in SOURCES:
        # Sort the archive names, independent of the host's path ordering.
        yield from sorted(
            file.relative_to(ROOT).as_posix() for file in ROOT.glob(pattern)
        )


def require_clean_source():
    # Unrelated work outside the distribution list must never enter a package.
    tracked = set(
        subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT)
        .decode("utf8")
        .split("\0")
    )
    sources = list(source_list())
    if not set(sources).issubset(tracked):
        raise ValueError(
            "commit all package inputs or use --allow-dirty for a rehearsal"
        )
    # A deleted tracked file is absent from the filesystem walk. Ask Git
    # about the original path patterns as well, including staged deletions.
    patterns = [":(glob)" + pattern for pattern in SOURCES]
    changes = subprocess.check_output(
        ["git", "status", "--porcelain=v1", "--", *sorted(FILES), *patterns], cwd=ROOT
    )
    if changes:
        raise ValueError("package inputs differ from HEAD")


def write_zip(path):
    with zipfile.ZipFile(path, "w") as z:
        for name in source_list():
            f = ROOT / name
            if (
                not f.is_file()
                or f.is_symlink()
                or not f.resolve().is_relative_to(ROOT)
            ):
                raise ValueError(f"invalid source file {name}")
            info = zipfile.ZipInfo("custom-serializer-" + VERSION + "/" + name)
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            # Most bytes are already compressed timing samples. Store every
            # entry verbatim so the ZIP digest is independent of the host's
            # Deflate implementation. Normalize only the UTF-8 text inputs.
            if name in TIMINGS:
                data = f.read_bytes()
            else:
                text = f.read_text(encoding="utf-8")
                if "\x00" in text:
                    raise ValueError(f"binary source file {name}")
                data = text.encode("utf8")
            z.writestr(info, data, compress_type=zipfile.ZIP_STORED)
    with zipfile.ZipFile(path) as z:
        if z.testzip() is not None:
            raise ValueError("source archive failed CRC check")


def verify_crate_stream(data):
    """Require exactly one complete gzip member, including its CRC and length."""
    stream = zlib.decompressobj(16 + zlib.MAX_WBITS)
    try:
        while data:
            stream.decompress(data, 256 * 1024)
            if stream.unused_data:
                raise ValueError("trailing bytes after compressed crate")
            data = stream.unconsumed_tail
    except zlib.error as error:
        raise ValueError("invalid compressed crate") from error
    if not stream.eof:
        raise ValueError("truncated compressed crate")


def unpack_crate(path, dest):
    # Cargo adds manifest and VCS metadata. Everything else must also be
    # approved for the source ZIP, even if an include pattern regresses.
    generated = {"Cargo.toml", "Cargo.toml.orig", "Cargo.lock", ".cargo_vcs_info.json"}
    notices = client_packages.license_files(ROOT)
    if path.stem == f"custom-serializer-derive-{VERSION}":
        allowed = {
            source.removeprefix("crates/derive/")
            for source in source_list()
            if source.startswith("crates/derive/src/")
        }
    elif path.stem == f"custom-serializer-{VERSION}":
        manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf8"))
        includes = manifest["package"]["include"]
        allowed = {
            source
            for source in source_list()
            if source.startswith(("src/", "tests/", "examples/"))
            or (source.endswith(".md") and f"/{source}" in includes)
        }
    else:
        raise ValueError("unexpected crate name")
    allowed.update(notices)
    with tarfile.open(path, "r:gz") as t:
        for member in t:
            name = Path(member.name)
            if (
                not member.isfile()
                or name.parts[0] != path.stem
                or ".." in name.parts
                or name.is_absolute()
            ):
                raise ValueError("invalid crate member")
            rel = name.relative_to(path.stem).as_posix()
            if rel not in generated and rel not in allowed:
                raise ValueError(f"unexpected package member {name}")
            f = dest / name
            f.parent.mkdir(exist_ok=True, parents=True)
            with f.open("xb") as out:
                shutil.copyfileobj(t.extractfile(member), out)
    extracted = dest / path.stem
    for name, data in notices.items():
        file = extracted / name
        if not file.is_file() or file.read_bytes() != data:
            raise ValueError(f"missing or incorrect crate license file {name}")
    return extracted


def checksums(dest):
    files = sorted([*dest.glob("*.zip"), *dest.glob("*.crate")])
    expected = {f"{name}-{VERSION}.crate" for name in NAMES}
    expected.add(f"custom-serializer-{VERSION}-source.zip")
    if {f.name for f in files} != expected or any(f.is_symlink() for f in files):
        raise ValueError("expected the two versioned crate files and one source ZIP")
    lines = []
    for file in files:
        data = file.read_bytes()
        if file.suffix == ".crate":
            verify_crate_stream(data)
        lines.append(f"{hashlib.sha256(data).hexdigest()}  {file.name}\n")
    return "".join(lines)


def build(temp, offline, dirty, native_clients=None):
    stage = temp / "release"
    stage.mkdir()
    archive = stage / ("custom-serializer-" + VERSION + "-source.zip")
    write_zip(archive)
    with zipfile.ZipFile(archive) as z:
        z.extractall(temp / "source")
    source = temp / "source" / ("custom-serializer-" + VERSION)
    if native_clients is not None:
        client_packages.verify_rebuild(source, native_clients, offline)
    env = {**os.environ, "CARGO_TARGET_DIR": str(TARGET / "packaging")}
    env.setdefault("CARGO_BUILD_JOBS", "1")

    def cargo(*args, cwd=ROOT):
        subprocess.run(
            ["cargo", *args, *(["--offline"] if offline else [])],
            cwd=cwd,
            env=env,
            check=True,
        )

    # The unpublished derive crate cannot be resolved from the public index.
    # Verify the actual archived derive code through a temporary local patch.
    def local_derive(directory):
        return [
            "--config",
            'patch.crates-io.custom-serializer-derive.path="'
            + directory.as_posix()
            + '"',
        ]

    cfg = []
    # An older, longer .crate can leave a suffix when Cargo copies over it.
    # Keep compilation cached, but create archives in this build's fresh tree.
    archives = temp / "archives"
    for name in NAMES:
        cargo(
            "package",
            "--locked",
            "--no-verify",
            "--target-dir",
            str(archives),
            "-p",
            name,
            # Keep the patch identical to the workspace dependency during packaging.
            *(local_derive(ROOT / "crates/derive") if name == NAMES[1] else []),
            *(["--allow-dirty"] if dirty else []),
        )
        file = name + "-" + VERSION + ".crate"
        crate = stage / file
        shutil.copyfile(archives / "package" / file, crate)
        extracted = unpack_crate(crate, temp / "crates")
        if name == NAMES[0]:
            cfg = local_derive(extracted)
        else:
            cargo("test", "--quiet", "--locked", "--all-features", *cfg, cwd=extracted)
            cargo(
                "check",
                "--quiet",
                "--locked",
                "--no-default-features",
                "--lib",
                *cfg,
                cwd=extracted,
            )
    for pair in COMPARISONS:
        subprocess.run(
            [sys.executable, "-B", "tools/bench.py", "--compare", *pair],
            cwd=source,
            env=env,
            check=True,
        )
    for pair in PILOT_COMPARISONS:
        subprocess.run(
            [sys.executable, "-B", "tools/pilot.py", "--compare", *pair],
            cwd=source,
            env=env,
            check=True,
        )
    # Use a small saved pair from the extracted ZIP to exercise the template,
    # pilot verifier and script imports outside the working tree.
    subprocess.run(
        [
            sys.executable,
            "-B",
            "-S",
            "tools/report.py",
            "--pilot-pair",
            *PAGING,
            "--output",
            str((temp / "paging.html").resolve()),
        ],
        cwd=source,
        env=env,
        check=True,
    )
    for command in (
        "bench",
        "build",
        "candidate",
        "check",
        "client_packages",
        "clients",
        "interop",
        "package",
        "pilot",
    ):
        subprocess.run(
            [sys.executable, "-B", f"tools/{command}.py", "--help"],
            cwd=source,
            env=env,
            check=True,
            stdout=subprocess.DEVNULL,
        )
    cargo("run", "--quiet", "--locked", "--example", "parts", cwd=source)
    cargo("run", "--quiet", "--locked", "--example", "workflow", cwd=source)
    sums = checksums(stage)
    (stage / "SHA256SUMS").write_bytes(sums.encode("ascii"))
    print(sums, flush=True)
    return stage


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--offline", action="store_true")
    p.add_argument(
        "--allow-dirty", action="store_true", help="Local packaging rehearsal only"
    )
    p.add_argument("--output", type=Path, default=ROOT / "dist" / VERSION)
    p.add_argument("--verify", action="store_true")
    p.add_argument(
        "--reproduce-native",
        type=Path,
        metavar="CLIENTS",
        help="Check the native wheel in CLIENTS against a fresh source ZIP build",
    )
    p.add_argument("--tag", help="If supplied must match the workspace version")
    args = p.parse_args()
    if args.reproduce_native and args.verify:
        p.error("--reproduce-native requires a new source build")
    if args.tag and args.tag != "v" + VERSION:
        p.error("tag and version do not match")
    if args.tag and args.allow_dirty:
        p.error("a tagged build requires a clean checkout")
    dest = args.output.resolve()
    if args.verify:
        if checksums(dest) != (dest / "SHA256SUMS").read_text(encoding="ascii"):
            raise ValueError("package checksums disagree")
        print("Verified local distribution", VERSION)
        return
    if dest.exists():
        p.error("choose a new output directory to avoid replacing earlier artifacts")
    if not args.allow_dirty:
        require_clean_source()
    TARGET.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="custom-serializer-") as temp:
        stage = build(Path(temp), args.offline, args.allow_dirty, args.reproduce_native)
        shutil.copytree(stage, dest)
    print(dest, flush=True)


if __name__ == "__main__":
    main()
