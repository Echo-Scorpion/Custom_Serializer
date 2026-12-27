# Custom Serializer 0.3.0 · Private preview

Open `inventory.html` in a current browser to try the read-only inventory demo. It contains synthetic data, the real generated reader, and packets verified by Rust. Choose a layout, apply a delivery, or skip an update and recover. The file works offline.

## Use the project

The portable download works on every supported platform. The other downloads add one CPython accelerator. Choose `cp313` for Python 3.13 or `cp314` for Python 3.14 on Windows x64. On x86-64 Linux, choose `cp313` with a compatible manylinux tag. If pip rejects the native wheel, use the portable wheel and the same schema.

- Extract `custom-serializer-0.3.0-source.zip` and start with `README.md`. Run `cargo test --workspace --all-features --locked` there. Use a path dependency on the source tree for Rust projects. The two separate Cargo archives are private packaging checks.
- Use the Python wheel ending in `py3-none-any.whl` with Python 3.11 or newer. A native wheel, if present, accelerates General on the platform and CPython ABI indicated by its filename. The portable client works alone. See `bindings/README.md` inside the source archive.
- The npm tarball contains ESM and TypeScript declarations. Install with `npm install --ignore-scripts ./custom-serializer-reference-0.3.0.tgz`. Use Node 24 for the development tools.
- Read `docs/pilot.md` for the timing method, the controls and the limits of the demo. See `docs/adoption.md` before trying the integration in another application.

## Check the files

Compare the downloaded ZIP with the accompanying SHA256SUMS from the trusted release location. After extraction, run `sha256sum -c SHA256SUMS` inside the extracted directory, or use `python tools/candidate.py --verify PATH_TO_ZIP` from a trusted source checkout to check all embedded files. The checksums detect accidental changes. Anyone who can replace both an archive and its accompanying checksum can change both.

The format is experimental. Keep a compatible fallback and authorize each stream separately. No release has been published to a registry.
