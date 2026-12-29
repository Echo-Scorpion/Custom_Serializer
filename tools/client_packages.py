"""Build and test local Python and TypeScript packages without publishing."""

import argparse
import base64
import csv
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile
from pathlib import Path
from urllib.parse import quote

if __package__:
    from . import clients
else:
    import clients

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf8"))["workspace"][
    "package"
]["version"]
WHEEL = f"custom_serializer-{VERSION}-py3-none-any.whl"
NPM = f"custom-serializer-reference-{VERSION}.tgz"
LICENSE_FILES = ("LICENSE", "NOTICE.md")
EXTENSION = re.compile(
    rf"custom_serializer_native-{re.escape(VERSION)}-cp\d+t?-cp\d+t?-[\w.]+\.whl"
)


def license_files(root):
    """Read the project's license and notice with LF line endings."""
    return {
        name: (root / name).read_text(encoding="utf8").encode("utf8")
        for name in LICENSE_FILES
    }


def portable_inventory(raw):
    """Use package identities for local crates, preserving all dependency edges."""

    def replace(value):
        if isinstance(value, list):
            return [replace(item) for item in value]
        if isinstance(value, dict):
            return {k: replace(v) for k, v in value.items()}
        if not isinstance(value, str):
            return value
        if value.startswith("path+file:"):
            package = value.rpartition("#")[2]
            if not re.fullmatch(
                r"custom-serializer(?:-native)?@[\w.+-]+(?: bin-target-\d+)?", package
            ):
                raise ValueError("unexpected local crate in dependency inventory")
            return "pkg:cargo/" + package.replace(" ", "#")
        if value.startswith("pkg:cargo/") and "?download_url=file:" in value:
            package, origin = value.split("?download_url=file:", 1)
            _, sep, part = origin.partition("#")
            return package + sep + part
        return value

    document = replace(json.loads(raw))
    return (json.dumps(document, sort_keys=True, indent=2) + "\n").encode("utf8")


def checksums(directory, *, native):
    files = {p.name for p in directory.iterdir() if p.name != "SHA256SUMS"}
    extensions = {name for name in files if EXTENSION.fullmatch(name)}
    if (
        files != {WHEEL, NPM} | extensions
        or len(extensions) != int(native)
        or any(p.is_symlink() or not p.is_file() for p in directory.iterdir())
    ):
        raise ValueError("unexpected client artifact inventory")
    return "".join(
        f"{hashlib.sha256((directory / name).read_bytes()).hexdigest()}  {name}\n"
        for name in sorted(files)
    )


def npm():
    executable = shutil.which("npm.cmd" if os.name == "nt" else "npm")
    if not executable:
        raise RuntimeError("npm required to pack TypeScript")
    return executable


def copy_inputs(root, folder, names):
    folder.mkdir()
    for name in names:
        source = root / name
        if not source.is_file() or source.is_symlink() or source.resolve() != source:
            raise ValueError(f"unexpected input {name}")
        target = folder / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(source.read_text(encoding="utf8").encode("utf8"))


def wheel_record(entries, record):
    """The wheels use sorted, SHA-256 hashed RECORD rows."""
    text = io.StringIO()
    rows = csv.writer(text, lineterminator="\n")
    for name, data in sorted(entries.items()):
        digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=")
        rows.writerow((name, "sha256=" + digest.decode("ascii"), len(data)))
    rows.writerow((record, "", ""))
    return text.getvalue().encode("utf8")


def verify_record(archive, record):
    entries = {n: archive.read(n) for n in archive.namelist() if n != record}
    if archive.read(record) != wheel_record(entries, record):
        raise ValueError("wheel RECORD disagrees with its contents")


def write_portable_wheel(source, path):
    """Normalize setuptools' host-specific ZIP attributes and metadata."""
    meta = f"custom_serializer-{VERSION}.dist-info/"
    record = meta + "RECORD"
    names = source.namelist()
    if len(names) != len(set(names)) or record not in names:
        raise ValueError("expected one entry per portable wheel member")
    entries = {n: source.read(n) for n in sorted(names) if n != record}
    entries[meta + "METADATA"] = entries[meta + "METADATA"].replace(b"\r\n", b"\n")
    entries[record] = wheel_record(entries, record)
    with zipfile.ZipFile(path, "w") as dest:
        for name, data in entries.items():
            entry = zipfile.ZipInfo(name, (2024, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            dest.writestr(entry, data, compress_type=zipfile.ZIP_STORED)


def build_portable(work, stage, env):
    from wheel.wheelfile import WheelFile

    python = work / "python"
    copy_inputs(
        ROOT / "bindings/python",
        python,
        [
            "pyproject.toml",
            *LICENSE_FILES,
            "custom_serializer/__init__.py",
            "custom_serializer/py.typed",
        ],
    )
    subprocess.run(
        [
            sys.executable,
            "-m",
            "pip",
            "--disable-pip-version-check",
            "wheel",
            "--no-deps",
            "--no-index",
            "--no-build-isolation",
            "--no-cache-dir",
            "--wheel-dir",
            work / "portable",
            ".",
        ],
        cwd=python,
        env=env,
        check=True,
    )
    # Validate the backend's hashes as we read, then rehash the final bytes.
    with WheelFile(work / "portable" / WHEEL) as reader:
        write_portable_wheel(reader, stage / WHEEL)
    ts = work / "typescript"
    source = ROOT / "bindings/typescript"
    copy_inputs(
        source, ts, ["package.json", "tsconfig.json", "index.ts", *LICENSE_FILES]
    )
    subprocess.run(
        [
            "node",
            source / "node_modules/typescript/bin/tsc",
            "--outDir",
            "lib",
            "--noEmit",
            "false",
            "--declaration",
        ],
        cwd=ts,
        env=env,
        check=True,
    )
    subprocess.run(
        [npm(), "pack", "--offline", "--ignore-scripts", "--pack-destination", stage],
        cwd=ts,
        env=env,
        check=True,
    )


def stage_native(root, dest):
    """Keep the core's Cargo identity independent of the checkout directory."""
    copy_inputs(
        root / "bindings/native",
        dest,
        ["Cargo.toml", "Cargo.lock", "pyproject.toml", "src/lib.rs", *LICENSE_FILES],
    )
    sources = [p.relative_to(root) for p in (root / "src").rglob("*.rs")]
    copy_inputs(root, dest / "core", ["Cargo.toml", *sources])

    # Cargo hashes paths outside the workspace even with --remap-path-prefix.
    # Keep the dependency under this workspace, but retain its own manifest
    # and the extension's small lockfile by excluding it from membership.
    manifest = dest / "Cargo.toml"
    original = manifest.read_text(encoding="utf8")
    expected = tomllib.loads(original)
    dep = expected["dependencies"]["custom-serializer"]
    if dep["path"] != "../.." or "exclude" in expected["workspace"]:
        raise ValueError("unexpected native workspace configuration")
    dep["path"] = "core"
    expected["workspace"]["exclude"] = ["core"]
    staged = original.replace('path = "../.."', 'path = "core"', 1).replace(
        "[workspace]", '[workspace]\nexclude = ["core"]', 1
    )
    if tomllib.loads(staged) != expected:
        raise ValueError("could not relocate the native workspace")
    manifest.write_bytes(staged.encode("utf8"))


def build_extension(work, stage, env, offline, root=ROOT):
    # WheelFile verifies Maturin's records and writes the new inventory digest.
    from wheel.wheelfile import WheelFile

    native = work.resolve() / "native"
    stage_native(root, native)
    rustup = Path(env.get("RUSTUP_HOME", Path.home() / ".rustup"))
    cargo = Path(env.get("CARGO_HOME", Path.home() / ".cargo"))
    flags = [
        f"--remap-path-prefix={native}=/workspace/custom-serializer",
        f"--remap-path-prefix={cargo}=/cargo",
        f"--remap-path-prefix={rustup}=/rustup",
    ]
    if sys.platform == "win32":
        flags += ["-C", "link-arg=/Brepro", "-C", "link-arg=/PDBALTPATH:%_PDB%"]
    target = env.get("CUSTOM_SERIALIZER_NATIVE_TARGET", root / "target/native-remap")
    build_env = dict(
        env,
        CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags),
        CARGO_TARGET_DIR=str(target),
        PYO3_PYTHON=sys.executable,
    )
    subprocess.run(
        [
            sys.executable,
            "-m",
            "maturin",
            "build",
            "--locked",
            "--release",
            "--manifest-path",
            "Cargo.toml",
            "--interpreter",
            sys.executable,
            "--out",
            work,
            *(["--offline"] if offline else []),
        ],
        cwd=native,
        env=build_env,
        check=True,
    )
    sources = list(work.glob("*.whl"))
    if len(sources) != 1 or not EXTENSION.fullmatch(sources[0].name):
        raise ValueError("expected one CPython extension wheel")
    original = sources[0]
    with (
        WheelFile(original, "r") as reader,
        WheelFile(stage / original.name, "w", compression=zipfile.ZIP_STORED) as writer,
    ):
        for name in sorted(reader.namelist()):
            if name.endswith(".dist-info/RECORD"):
                continue
            data = reader.read(name)
            if name.endswith(".cyclonedx.json"):
                data = portable_inventory(data)
            writer.writestr(name, data)
    return stage / original.name


def build_environment():
    # WheelFile reads the current process environment when it writes timestamps.
    os.environ["SOURCE_DATE_EPOCH"] = "1704067200"
    env = {**os.environ, "PYTHONUTF8": "1", "PYTHONDONTWRITEBYTECODE": "1"}
    env.setdefault("CARGO_BUILD_JOBS", "1")
    return env


def verify_rebuild(source, clients, offline):
    """Build from an unpacked source ZIP without sharing the previous target."""
    with tempfile.TemporaryDirectory(prefix="serializer-rebuild-") as tmp:
        work = Path(tmp).resolve()
        stage = work / "wheels"
        stage.mkdir()
        env = build_environment()
        env["CUSTOM_SERIALIZER_NATIVE_TARGET"] = str(work / "target")
        rebuilt = build_extension(work, stage, env, offline, source.resolve())
        if rebuilt.read_bytes() != (clients / rebuilt.name).read_bytes():
            raise ValueError("native wheel differs when rebuilt from the source ZIP")
        print(f"Reproduced {rebuilt.name} byte for byte from the source ZIP")


def check_content(name, raw):
    for path in (ROOT, Path.home(), Path(sys.executable).parent):
        for variant in {str(path), path.as_posix(), quote(path.as_posix())}:
            if len(variant) > 3 and variant.encode("utf8").lower() in raw.lower():
                raise ValueError(f"local build path found in {name}")


def verify_files(folder, native):
    digest = checksums(folder, native=native)
    notices = license_files(ROOT)
    if digest != (folder / "SHA256SUMS").read_text(encoding="ascii"):
        raise ValueError("client checksums disagree")
    for path in folder.glob("*.whl"):
        ext = path.name != WHEEL
        meta = (
            "custom_serializer_native" if ext else "custom_serializer"
        ) + f"-{VERSION}.dist-info/"
        legal = {meta + "licenses/" + name: data for name, data in notices.items()}
        common = {meta + "METADATA", meta + "WHEEL", meta + "RECORD", *legal}
        with zipfile.ZipFile(path) as z:
            names = set(z.namelist())
            if len(names) != len(z.namelist()) or z.testzip() is not None:
                raise ValueError("damaged or repeated wheel entries")
            if ext:
                libraries = {
                    n
                    for n in names
                    if re.fullmatch(
                        r"_custom_serializer_native/_custom_serializer_native[\w.-]*\.(pyd|so)",
                        n,
                    )
                }
                expected = (
                    common
                    | libraries
                    | {
                        "_custom_serializer_native/__init__.py",
                        meta + "sboms/custom-serializer-native.cyclonedx.json",
                    }
                )
                if len(libraries) != 1:
                    raise ValueError("expected one native library")
            else:
                expected = common | {
                    "custom_serializer/__init__.py",
                    "custom_serializer/py.typed",
                    meta + "top_level.txt",
                }
            if names != expected:
                raise ValueError(f"unexpected wheel entries {names ^ expected}")
            if any(z.read(name) != data for name, data in legal.items()):
                raise ValueError("wheel license files differ from the project")
            verify_record(z, meta + "RECORD")
            for name in names:
                check_content(name, z.read(name))
    with tarfile.open(folder / NPM, mode="r:gz") as archive:
        legal = {"package/" + name: data for name, data in notices.items()}
        required = {
            "package/package.json",
            "package/lib/index.js",
            "package/lib/index.d.ts",
            *legal,
        }
        for member in archive:
            if member.name not in required or not member.isfile():
                raise ValueError(f"unexpected package entry {member.name}")
            required.remove(member.name)
            data = archive.extractfile(member).read()
            check_content(member.name, data)
            if member.name in legal and data != legal[member.name]:
                raise ValueError("npm license files differ from the project")
            if (
                member.name == "package/package.json"
                and json.loads(data).get("private") is not True
            ):
                raise ValueError("expected private JavaScript package")
        if required:
            raise ValueError(f"missing package entries {required}")
    print(digest, flush=True)


def install(stage, app):
    app.mkdir()
    (app / "package.json").write_text(
        '{"type":"module","private":true}', encoding="ascii"
    )
    subprocess.run(
        [
            sys.executable,
            "-m",
            "pip",
            "--disable-pip-version-check",
            "install",
            "--no-index",
            "--no-deps",
            "--no-compile",
            "--target",
            app,
            *sorted(stage.glob("*.whl")),
        ],
        cwd=app,
        check=True,
    )
    subprocess.run(
        [
            npm(),
            "install",
            "--offline",
            "--ignore-scripts",
            "--no-fund",
            "--no-audit",
            "--no-package-lock",
            stage / NPM,
        ],
        cwd=app,
        check=True,
    )


def exercise(stage, app, native, offline, stress):
    install(stage, app)
    for test in ["test_clients.py"] + (["test_native.py"] if native else []):
        shutil.copyfile(ROOT / "bindings/python" / test, app / test)
        subprocess.run(
            [sys.executable, "-X", "utf8", "-B", "-S", test], cwd=app, check=True
        )
    clients.run_consumers(
        app, installed=True, typecheck=True, offline=offline, stress=stress
    )


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--offline", action="store_true")
    p.add_argument(
        "--native", action="store_true", help="Include a native wheel for this CPython"
    )
    p.add_argument(
        "--verify",
        action="store_true",
        help="Check the exact inventory, checksums and paths only",
    )
    p.add_argument(
        "--stress",
        action="store_true",
        help="Test every update bit in the installed packages",
    )
    p.add_argument("--output", type=Path, default=ROOT / "dist" / f"clients-{VERSION}")
    opt = p.parse_args()
    dest = opt.output.resolve()
    if opt.verify:
        verify_files(dest, opt.native)
        return
    if dest.exists():
        p.error("choose a new destination for this build")
    env = build_environment()
    with tempfile.TemporaryDirectory(prefix="serializer-clients-") as tmp:
        work = Path(tmp)
        stage = work / "stage"
        stage.mkdir()
        build_portable(work, stage, env)
        if opt.native:
            build_extension(work, stage, env, opt.offline)
        (stage / "SHA256SUMS").write_bytes(
            checksums(stage, native=opt.native).encode("ascii")
        )
        verify_files(stage, opt.native)
        exercise(stage, work / "app", opt.native, opt.offline, opt.stress)
        shutil.copytree(stage, dest)
    print(f"Installed and verified {dest.name}")


if __name__ == "__main__":
    main()
