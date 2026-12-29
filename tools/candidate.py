"""Combine verified Rust and client distributions and an offline demo."""

import argparse
import hashlib
import io
import re
import shutil
import tempfile
import zipfile
from pathlib import Path

if __package__:
    from . import client_packages as clients
    from . import package
else:
    import client_packages as clients
    import package

VERSION = package.VERSION
SOURCE = {f"{name}-{VERSION}.crate" for name in package.NAMES} | {
    f"custom-serializer-{VERSION}-source.zip"
}
FIXED = {
    *SOURCE,
    *clients.LICENSE_FILES,
    clients.WHEEL,
    clients.NPM,
    "inventory.html",
    "START-HERE.md",
}
MANIFEST = "SHA256SUMS"
RELEASE_TARGETS = (
    r"cp313-cp313-manylinux_2_\d+_x86_64",
    "cp313-cp313-win_amd64",
    "cp314-cp314-win_amd64",
)


def catalog(native, entries):
    extra = {name for name in entries if clients.EXTENSION.fullmatch(name)}
    if len(extra) != int(native):
        raise ValueError("wrong number of native wheels")
    return FIXED | extra


def check_names(names):
    if set(names) != catalog(len(names) > len(FIXED), names) or len(names) != len(
        set(names)
    ):
        raise ValueError("unexpected candidate inventory")


def digest(data, name):
    return f"{hashlib.sha256(data).hexdigest()}  {name}\n"


def save(path, files):
    check_names(files)
    sums = "".join(digest(data, name) for name, data in sorted(files.items()))
    with zipfile.ZipFile(path, "x") as z:
        for name, data in sorted({**files, MANIFEST: sums.encode("ascii")}.items()):
            info = zipfile.ZipInfo(name)
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            z.writestr(info, data, compress_type=zipfile.ZIP_STORED)


def verify(path):
    with zipfile.ZipFile(path) as z:
        names = z.namelist()
        if names.count(MANIFEST) != 1:
            raise ValueError("expected one candidate manifest")
        names.remove(MANIFEST)
        check_names(names)
        if any(
            entry.compress_type != zipfile.ZIP_STORED
            or entry.external_attr >> 16 != 0o100644
            for entry in z.infolist()
        ):
            raise ValueError("unexpected candidate entry")
        files = {name: z.read(name) for name in sorted(names)}
        sums = "".join(digest(data, name) for name, data in files.items())
        if sums.encode("ascii") != z.read(MANIFEST):
            raise ValueError("candidate content changed")
        for name, expected in clients.license_files(package.ROOT).items():
            if files[name] != expected:
                raise ValueError(f"incorrect candidate license file {name}")
        for name, data in files.items():
            if name.endswith(".crate"):
                package.verify_crate_stream(data)
        return files


def read_variant(folder):
    members = list(folder.iterdir())
    archives = [p for p in members if p.suffix == ".zip"]
    if (
        len(archives) != 1
        or set(members) != {archives[0], folder / MANIFEST}
        or any(p.is_symlink() or not p.is_file() for p in members)
    ):
        raise ValueError("expected a single candidate ZIP and checksum")
    path = archives[0]
    data = path.read_bytes()
    expected = digest(data, path.name).encode("ascii")
    if (folder / MANIFEST).read_bytes() != expected:
        raise ValueError("native archive checksum mismatch")
    files = verify(io.BytesIO(data))
    wheels = set(files) - FIXED
    if len(wheels) != 1:
        raise ValueError("native candidate required")
    wheel = wheels.pop()
    platform = wheel.removeprefix(f"custom_serializer_native-{VERSION}-").removesuffix(
        ".whl"
    )
    if path.name != f"custom-serializer-{VERSION}-{platform}.zip":
        raise ValueError("archive does not match its native wheel")
    del files[wheel]
    return platform, path.name, data, files


def combine(folders, dest):
    """Require identical shared bytes from every platform before collecting a release."""
    if dest.exists():
        raise ValueError("choose a new release destination")
    remaining = set(RELEASE_TARGETS)
    shared = None
    with tempfile.TemporaryDirectory(prefix="serializer-delivery-") as work:
        stage = Path(work)
        for folder in folders:
            platform, name, data, files = read_variant(folder)
            target = next((p for p in remaining if re.fullmatch(p, platform)), None)
            if target is None:
                raise ValueError(f"unexpected or duplicate platform {platform}")
            remaining.remove(target)
            if shared is None:
                shared = files
            elif files != shared:
                changed = sorted(n for n in FIXED if files[n] != shared[n])
                raise ValueError(f"shared files differ on {platform}: {changed}")
            (stage / name).write_bytes(data)
        if remaining:
            raise ValueError("missing release platforms")
        portable = stage / f"custom-serializer-{VERSION}-portable.zip"
        save(portable, shared)
        verify(portable)
        checks = "".join(
            digest(p.read_bytes(), p.name) for p in sorted(stage.glob("*.zip"))
        )
        (stage / MANIFEST).write_bytes(checks.encode("ascii"))
        shutil.copytree(stage, dest)
    print("Verified all native and portable downloads")


def assemble(source, packages, demo, dest, native):
    if dest.exists():
        raise ValueError("choose a new candidate directory")
    if package.checksums(source) != (source / MANIFEST).read_text(encoding="ascii"):
        raise ValueError("source checksums disagree")
    clients.verify_files(packages, native)
    if demo.is_symlink() or not demo.is_file():
        raise ValueError("expected a regular HTML demo")
    preview = demo.read_bytes()
    clients.check_content("inventory.html", preview)
    if any(
        part not in preview
        for part in (
            b"Offline replay",
            b"data:text/javascript;base64,",
            b"default-src 'none'",
            b'id="capture"',
        )
    ):
        raise ValueError("expected the offline inventory demo")
    start = (package.ROOT / "START-HERE.md").read_text(encoding="utf8").encode("utf8")
    client_files = {
        p.name: p.read_bytes() for p in packages.iterdir() if p.name != MANIFEST
    }
    contents = {
        "inventory.html": preview,
        "START-HERE.md": start,
        **clients.license_files(package.ROOT),
        **{name: (source / name).read_bytes() for name in SOURCE},
        **client_files,
    }
    platform = "portable"
    if native:
        [wheel] = [name for name in client_files if clients.EXTENSION.fullmatch(name)]
        platform = wheel.removeprefix(
            f"custom_serializer_native-{VERSION}-"
        ).removesuffix(".whl")
    name = f"custom-serializer-{VERSION}-{platform}.zip"
    with tempfile.TemporaryDirectory(prefix="serializer-candidate-") as work:
        stage = Path(work)
        path = stage / name
        save(path, contents)
        verify(path)
        (stage / MANIFEST).write_bytes(digest(path.read_bytes(), name).encode("ascii"))
        shutil.copytree(stage, dest)
    print(f"Verified {name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path)
    parser.add_argument("--clients", type=Path)
    parser.add_argument("--demo", type=Path)
    parser.add_argument("--native", action="store_true")
    parser.add_argument("--output", type=Path)
    parser.add_argument(
        "--combine",
        type=Path,
        nargs=len(RELEASE_TARGETS),
        help="Combine the verified Linux and Windows candidate folders and derive one portable ZIP",
    )
    parser.add_argument(
        "--verify",
        type=Path,
        help="Verify the contents of a candidate ZIP without extracting or installing anything",
    )
    opt = parser.parse_args()
    assembly = (opt.source, opt.clients, opt.demo)
    if opt.combine:
        if not opt.output or any(assembly) or opt.verify or opt.native:
            parser.error("use --combine with only --output")
        combine(opt.combine, opt.output)
    elif opt.verify:
        verify(opt.verify)
        print("Verified all embedded files")
    elif all(assembly) and opt.output:
        assemble(opt.source, opt.clients, opt.demo, opt.output, opt.native)
    else:
        parser.error(
            "supply --source --clients --demo --output, --combine with --output, or --verify"
        )


if __name__ == "__main__":
    main()
