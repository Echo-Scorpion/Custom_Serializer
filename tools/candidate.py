"""Combine verified Rust and client distributions and an offline demo."""

import argparse
import hashlib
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
FIXED = {*SOURCE, clients.WHEEL, clients.NPM, "inventory.html", "START-HERE.md"}
MANIFEST = "SHA256SUMS"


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
        sums = "".join(digest(z.read(name), name) for name in sorted(names))
        if sums.encode("ascii") != z.read(MANIFEST):
            raise ValueError("candidate content changed")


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
        "--verify",
        type=Path,
        help="Verify the contents of a candidate ZIP without extracting or installing anything",
    )
    opt = parser.parse_args()
    if opt.verify:
        verify(opt.verify)
        print("Verified all embedded files")
    elif all((opt.source, opt.clients, opt.demo, opt.output)):
        assemble(opt.source, opt.clients, opt.demo, opt.output, opt.native)
    else:
        parser.error("supply --source --clients --demo --output or --verify")


if __name__ == "__main__":
    main()
