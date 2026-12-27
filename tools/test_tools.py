"""Regression checks for private distribution and benchmark evidence."""

import csv
import gzip
import tempfile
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
        self.assertEqual(counts["update", "200"], (12, 12, 12, 12))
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


class Distribution(unittest.TestCase):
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
