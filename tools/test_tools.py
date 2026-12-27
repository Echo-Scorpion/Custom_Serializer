"""Regression checks for private distribution and benchmark evidence."""

import csv
import gzip
import json
import subprocess
import tarfile
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

from tools import bench, package


class Evidence(unittest.TestCase):
    @staticmethod
    def samples():
        # Short deterministic series. Rows are already the string form read by CSV.
        for model, rows, action, codec in bench.expected_cases(["200"]):
            size = 0 if codec == "clone_rows" else 1000
            for i in range(11):
                ns = 100 if codec == "json" else 10
                yield [1, model, rows, action, codec, size, 1, i, ns]

    def report(self, records):
        with tempfile.TemporaryDirectory() as temp:
            file = Path(temp) / "samples.csv.gz"
            with gzip.open(file, "wt", encoding="ascii", newline="") as output:
                writer = csv.writer(output)
                writer.writerow(
                    "trial ownership rows operation codec bytes batch iteration ns".split()
                )
                writer.writerows(records)
            return list(bench.summarize(file))

    def test_tenfold_is_inclusive_and_matched_to_each_json_control(self):
        rows = self.report(self.samples())
        self.assertEqual(len(rows), len(set(bench.expected_cases(["200"]))))
        for row in rows:
            expected = 1 if row["codec"] == "json" else 10
            self.assertEqual(row["speedup"], expected)
            self.assertEqual(row["runs_ge10"], int(expected == 10))
            self.assertEqual(row["p95_ge10"], int(expected == 10))

    def test_comparison_counts_only_paired_binary_operations(self):
        a = self.report(self.samples())
        b = [row.copy() for row in reversed(a)]
        adverse = next(
            row for row in b if row["codec"] == "fixed" and row["operation"] == "write"
        )
        adverse.update(speedup=9.0, runs_ge10=0)
        counts = bench.compare(a, b)
        self.assertEqual(counts["codec", "200"], (56, 55, 55, 56))
        self.assertEqual(counts["update", "200"], (18, 18, 18, 18))
        with self.assertRaises(ValueError):
            bench.compare(a, b[:-1])
        b[0]["bytes"] += 1
        with self.assertRaises(ValueError):
            bench.compare(a, b)

    def test_reject_missing_cases_duplicate_iterations_and_changed_sizes(self):
        records = list(self.samples())
        for invalid in (records[:-11], records[:-1], records + [records[-1]]):
            with self.assertRaises(ValueError):
                self.report(invalid)
        records[0][5] += 1
        with self.assertRaises(ValueError):
            self.report(records)

    def test_reject_negative_time_and_mismatched_copy_control(self):
        records = list(self.samples())
        records[1][-1] = -5
        with self.assertRaises(ValueError):
            self.report(records)
        records = list(self.samples())
        for row in records:
            if row[4] == "copy_frame":
                row[5] += 1
        with self.assertRaises(ValueError):
            self.report(records)

    def test_delta_reuse_changes_allocation_only(self):
        for engine in ("known_delta", "delta_reuse", "known_delta_reuse"):
            records = list(self.samples())
            for row in records:
                if row[4] == engine:
                    row[5] += 1
            with self.assertRaisesRegex(ValueError, "delta size"):
                self.report(records)

    def test_update_sweep_covers_the_cutoff_and_all_placements(self):
        cases = list(bench.sweep_cases())
        self.assertEqual(len(set(cases)), 59 * 8)
        for placement in ("first", "last", "spread"):
            for changed in (25, 26):
                self.assertIn(
                    ("update", "200", f"{placement}_{changed}", "capped"), cases
                )

        def sweep(bad_cutoff):
            for model, size, action, engine in cases:
                changes = int(action.split("_")[1])
                full = engine in ("json", "postcard", "general") or (
                    engine == "capped" and changes > (26 if bad_cutoff else 25)
                )
                for i in range(101):
                    yield [
                        1,
                        model,
                        size,
                        action,
                        engine,
                        2000 if full else 100,
                        1,
                        i,
                        10,
                    ]

        self.assertEqual(len(self.report(sweep(False))), 59 * 8)
        with self.assertRaisesRegex(ValueError, "capped"):
            self.report(sweep(True))


class Distribution(unittest.TestCase):
    def test_both_comparisons_ship_table_and_raw_samples(self):
        included = set(package.source_list())
        for study in ("primary", "repeat", "sweep-primary", "sweep-repeat"):
            for name in ("summary.csv", "samples.csv.gz"):
                self.assertIn(f"docs/measurements/{study}/{name}", included)

    def test_archive_rejects_a_stray_readme_even_if_cargo_includes_it(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            for name in package.NAMES:
                path = root / f"{name}-{package.VERSION}.crate"
                with tarfile.open(path, "w:gz") as archive:
                    archive.addfile(tarfile.TarInfo(path.stem + "/local/README.md"))
                with self.assertRaisesRegex(ValueError, "unexpected package member"):
                    package.unpack_crate(path, root / "unpack")

    def test_cargo_manifest_rules_exclude_unrelated_nested_files(self):
        # Exercise Cargo's pattern matching with each real include list, even
        # when npm has never run and the checkout contains no local extras.
        for folder in ("", "crates/derive"):
            with self.subTest(folder=folder), tempfile.TemporaryDirectory() as temp:
                root = Path(temp).resolve()
                manifest = (package.ROOT / folder / "Cargo.toml").read_text(
                    encoding="utf8"
                )
                rules = tomllib.loads(manifest)["package"].get("include")
                config = (
                    '[package]\nname="test-package"\nversion="0.1.0"\nedition="2021"\n'
                )
                if rules is not None:
                    config += "include=" + json.dumps(rules) + "\n"
                (root / "Cargo.toml").write_text(config, encoding="utf8")
                for source in (
                    "src/lib.rs",
                    "src/nested/allowed.rs",
                    "src/local.md",
                    "bindings/typescript/node_modules/dependency/README.md",
                    "extra/SECURITY.md",
                    "extra/NOTICE.md",
                    "other/src/unrelated.rs",
                ):
                    f = root / source
                    f.parent.mkdir(parents=True, exist_ok=True)
                    f.write_bytes(b"")
                files = (
                    subprocess.check_output(
                        ["cargo", "package", "--allow-dirty", "--offline", "--list"],
                        cwd=root,
                        stderr=subprocess.PIPE,
                        text=True,
                    )
                    .replace("\\", "/")
                    .splitlines()
                )
                members = {f for f in files if "/" in f}
                self.assertEqual(members, {"src/lib.rs", "src/nested/allowed.rs"})

    def test_source_is_repeatable_and_includes_only_selected_inputs(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            (root / "readme.md").write_bytes(b"hello\r\nworld\n")
            (root / "local.txt").write_text("exclude me", encoding="ascii")
            (root / "samples.csv.gz").write_bytes(b"\0data")
            a = root / "source-a.zip"
            b = root / "source-b.zip"
            with patch.multiple(
                package,
                ROOT=root,
                FILES={"readme.md", "samples.csv.gz"},
                SOURCES=(),
                TIMINGS={"samples.csv.gz"},
            ):
                package.write_zip(a)
                package.write_zip(b)
            self.assertEqual(a.read_bytes(), b.read_bytes())
            with zipfile.ZipFile(a) as z:
                files = {Path(name).name: z.read(name) for name in z.namelist()}
            self.assertEqual(
                files, {"readme.md": b"hello\nworld\n", "samples.csv.gz": b"\0data"}
            )

    def test_unexpected_binary_input_fails(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            (root / "readme.md").write_bytes(b"text\0binary")
            with patch.multiple(package, ROOT=root, FILES={"readme.md"}, SOURCES=()):
                with self.assertRaises(ValueError):
                    package.write_zip(root / "source.zip")

    def test_checksum_inventory_and_byte_changes(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            with self.assertRaises(ValueError):
                package.checksums(root)
            for name in package.NAMES:
                (root / f"{name}-{package.VERSION}.crate").write_bytes(b"example")
            source = root / f"custom-serializer-{package.VERSION}-source.zip"
            source.write_bytes(b"example")
            expected = package.checksums(root)
            source.write_bytes(b"modified")
            self.assertNotEqual(package.checksums(root), expected)
            (root / "extra.zip").write_bytes(b"surplus")
            with self.assertRaises(ValueError):
                package.checksums(root)
