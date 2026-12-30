"""Regression checks for local distribution and benchmark evidence."""

import csv
import gzip
import io
import json
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

from tools import bench, candidate, client_packages, interop, package, pilot_results


def example_artifact(name):
    if name in client_packages.LICENSE_FILES:
        return client_packages.license_files(package.ROOT)[name]
    if name.endswith(".crate"):
        archive = io.BytesIO()
        with tarfile.open(fileobj=archive, mode="w") as tar:
            tar.addfile(tarfile.TarInfo(name.removesuffix(".crate") + "/Cargo.toml"))
        return gzip.compress(archive.getvalue(), mtime=0)
    return name.encode()


def write_test_tar(path, prefix, files):
    with tarfile.open(path, "w:gz") as tar:
        for name, data in files.items():
            entry = tarfile.TarInfo(f"{prefix}/{name}")
            entry.size = len(data)
            tar.addfile(entry, io.BytesIO(data))


class PrivateCandidate(unittest.TestCase):
    def make_variant(self, root, target, overrides=None):
        folder = root / target
        folder.mkdir()
        tag = candidate.VERSION
        name = f"custom-serializer-{tag}-{target}.zip"
        files = {path: example_artifact(path) for path in candidate.FIXED}
        files[f"custom_serializer_native-{tag}-{target}.whl"] = target.encode()
        files.update(overrides or {})
        path = folder / name
        candidate.save(path, files)
        (folder / candidate.MANIFEST).write_bytes(
            candidate.digest(path.read_bytes(), name).encode("ascii")
        )
        return folder

    def test_delivery_has_a_single_portable_copy_and_all_native_builds(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            folders = [
                self.make_variant(root, target)
                for target in (
                    "cp313-cp313-win_amd64",
                    "cp314-cp314-win_amd64",
                    "cp313-cp313-manylinux_2_34_x86_64",
                )
            ]
            output = root / "delivery"
            candidate.combine(folders, output)
            files = sorted(output.glob("*.zip"))
            self.assertEqual(len(files), 4)
            for file in files:
                candidate.verify(file)
            with zipfile.ZipFile(next(output.glob("*-portable.zip"))) as z:
                self.assertEqual(
                    set(z.namelist()), candidate.FIXED | {candidate.MANIFEST}
                )
                for name in candidate.FIXED:
                    self.assertEqual(z.read(name), example_artifact(name))
            for folder in folders:
                file = next(folder.glob("*.zip"))
                self.assertEqual((output / file.name).read_bytes(), file.read_bytes())
            expected = "".join(candidate.digest(f.read_bytes(), f.name) for f in files)
            self.assertEqual(
                (output / candidate.MANIFEST).read_bytes(), expected.encode("ascii")
            )
            with self.assertRaisesRegex(ValueError, "new"):
                candidate.combine(folders, output)

    def test_delivery_rejects_mixed_sources_duplicates_and_stale_manifests(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            a = self.make_variant(root, "cp313-cp313-win_amd64")
            b = self.make_variant(root, "cp314-cp314-win_amd64")
            c = self.make_variant(
                root,
                "cp313-cp313-manylinux_2_34_x86_64",
                {"inventory.html": b"changed"},
            )
            bad = self.make_variant(root, "cp310-cp310-win_amd64")
            output = root / "must-not-exist"
            for folders in ([a, b, c], [a, b, a], [a, b], [a, b, bad]):
                with self.subTest(folders=folders), self.assertRaises(ValueError):
                    candidate.combine(folders, output)
                self.assertFalse(output.exists())
            ok = self.make_variant(root, "cp313-cp313-manylinux_2_28_x86_64")
            (ok / candidate.MANIFEST).write_bytes(b"wrong")
            with self.assertRaisesRegex(ValueError, "checksum"):
                candidate.combine([a, b, ok], output)
            self.assertFalse(output.exists())

    def test_stale_crate_tail_is_detected_even_with_valid_checksums(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            name = f"custom-serializer-derive-{package.VERSION}.crate"
            folder = self.make_variant(
                root, "cp313-cp313-win_amd64", {name: example_artifact(name) + b"H\0\0"}
            )
            with self.assertRaisesRegex(ValueError, "trailing"):
                candidate.read_variant(folder)

    def test_candidate_rejects_replaced_notice_with_valid_checksums(self):
        with tempfile.TemporaryDirectory() as work:
            folder = self.make_variant(
                Path(work), "cp313-cp313-win_amd64", {"NOTICE.md": b"changed"}
            )
            with self.assertRaisesRegex(ValueError, "candidate license"):
                candidate.read_variant(folder)

    def test_variant_filename_must_match_the_native_wheel(self):
        with tempfile.TemporaryDirectory() as work:
            folder = self.make_variant(Path(work), "cp313-cp313-win_amd64")
            original = next(folder.glob("*.zip"))
            wrong = original.with_name(original.name.replace("cp313", "cp314"))
            original.rename(wrong)
            (folder / candidate.MANIFEST).write_bytes(
                candidate.digest(wrong.read_bytes(), wrong.name).encode("ascii")
            )
            with self.assertRaisesRegex(ValueError, "native wheel"):
                candidate.read_variant(folder)

    def test_candidate_can_be_checked_offline_and_excludes_unrelated_files(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            names = candidate.catalog(False, ())
            files = {name: example_artifact(name) for name in names}
            file = root / "demo.zip"
            candidate.save(file, files)
            candidate.verify(file)
            again = root / "again.zip"
            candidate.save(again, dict(reversed(list(files.items()))))
            self.assertEqual(file.read_bytes(), again.read_bytes())
            with zipfile.ZipFile(again, "a") as archive:
                archive.writestr("../wrong", b"no")
            with self.assertRaises(ValueError):
                candidate.verify(again)
            broken = root / "broken.zip"
            with zipfile.ZipFile(file) as source, zipfile.ZipFile(broken, "w") as dest:
                for name in source.namelist():
                    data = source.read(name)
                    dest.writestr(
                        name, data + b"!" if name == "inventory.html" else data
                    )
            with self.assertRaises(ValueError):
                candidate.verify(broken)
            with self.assertRaises(ValueError):
                candidate.save(root / "unrelated.zip", dict(files, extra=b"no"))


def repack(root, header, records):
    # Both files contain identical observations with different gzip headers and
    # CSV line endings. A compressed checksum alone cannot identify a repeat.
    folders = [Path(root) / "first", Path(root) / "second"]
    for i, folder in enumerate(folders):
        folder.mkdir()
        out = io.StringIO()
        csv.writer(out, lineterminator=("\n", "\r\n")[i]).writerows([header, *records])
        (folder / "samples.csv.gz").write_bytes(
            gzip.compress(out.getvalue().encode("ascii"), mtime=i)
        )
    return folders


def save_pilot_archive(path, info, header, rows, compute):
    path.mkdir()
    data = path / "samples.csv.gz"
    with gzip.open(data, "wt", encoding="ascii", newline="") as out:
        csv.writer(out).writerows([header, *rows])
    design = info["design"]
    info = dict(
        dict(
            arch="x86_64",
            platform="Test",
            version="0.3.0",
            python="3.13",
            rustc="1.93",
            node="v24",
            profile="release",
            warmups=4,
            packages=design["native"],
            clients="a" * 64 if design["native"] else None,
            extra={"orjson": "3", "msgspec": "1"} if design["fast"] else {},
        ),
        **info,
        sample_sha256=pilot_results.checksum(data),
    )
    (path / "study.json").write_text(json.dumps(info), encoding="ascii")
    (path / "summary.csv").write_bytes(
        pilot_results.summary_bytes(compute(rows, **info["design"]))
    )
    return path


class PilotEvidence(unittest.TestCase):
    def test_paired_gain_rejects_repeated_samples_or_a_different_machine(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fixture = {
                "design": {"runs": 1, "samples": 1, "fast": False, "native": False},
                "arch": "same",
                "sample_sha256": "a",
            }
            for name in ("a", "b"):
                (root / name).mkdir()
                (root / name / "study.json").write_text(
                    json.dumps(fixture), encoding="ascii"
                )
            with self.assertRaisesRegex(ValueError, "same samples"):
                pilot_results.compare(root / "a", root / "b")
            fixture.update(arch="different", sample_sha256="b")
            (root / "b" / "study.json").write_text(
                json.dumps(fixture), encoding="ascii"
            )
            with self.assertRaisesRegex(ValueError, "different"):
                pilot_results.compare(root / "a", root / "b")

    def samples(self):
        cases = pilot_results.scenarios()
        self.assertIn((200, "known", 1), cases)
        self.assertIn((200, "discover", 8), cases)
        self.assertIn((16, "fresh", 0), cases)
        self.assertIn((1, "open", 0), cases)
        rows = []
        for n, mode, changed in cases:
            for name in pilot_results.routes(False, False):
                for sample in range(3):
                    factor = 1 if name == "general" else 10
                    rows.append(
                        (
                            1,
                            n,
                            mode,
                            changed,
                            name,
                            sample,
                            200,
                            1,
                            2,
                            4,
                            2,
                            1,
                            10 * factor,
                        )
                    )
        rows.extend(
            (1, 0, "empty", 0, "pipe", i, 0, 0, 0, 2, 0, 0, 5) for i in range(3)
        )
        return rows

    def test_pilot_report_uses_unrounded_paired_samples_and_exact_controls(self):
        from tools import report

        design = dict(runs=1, samples=3, native=False, fast=False)

        def archive(folder, ns):
            rows = []
            for row in self.samples():
                if row[4] == "json":
                    row = (*row[:-1], ns)
                elif row[4] == "general":
                    row = (*row[:-1], 100000 if row[5] < 2 else 200000)
                elif row[4] == "json-basic":
                    row = (*row[:-1], 50000)
                rows.append(row)
            return save_pilot_archive(
                folder,
                dict(design=design),
                pilot_results.HEADER,
                rows,
                pilot_results.summarize,
            )

        with tempfile.TemporaryDirectory() as tmp:
            a = archive(Path(tmp) / "a", 1000000)
            b = archive(Path(tmp) / "b", 999999)
            (panel,) = report.pilot_pairs([(a, b)])
            self.assertEqual(len(panel["rows"]), len(pilot_results.scenarios()))
            self.assertEqual(panel["runs"], 1)
            self.assertEqual(panel["samples"], 3)
            row = panel["rows"][0]
            self.assertEqual(row["values"], [[100000, 200000, 200]] * 2)
            best = row["controls"]["Fastest checked JSON"]
            self.assertEqual(best[0]["pass"], [True, False])
            self.assertEqual(best[1]["pass"], [False, False])
            self.assertEqual(best[1]["gain"], [9.99999, 4.999995])
            self.assertEqual(best[0]["runs"], [1, 0])
            self.assertEqual(best[0]["residual_ns"], 99996)
            self.assertEqual(best[1]["within_budget"], 1)
            self.assertEqual(row["controls"]["json-basic"][0]["within_budget"], 0)
            self.assertEqual(panel["pipe_ns"], [5, 5])
            self.assertIn("portable", panel["note"])
            self.assertEqual(row["controls"]["json-basic"][0]["gain"], [0.5, 0.25])
            with self.assertRaisesRegex(ValueError, "same samples"):
                report.pilot_pairs([(a, a)])
            (b / "summary.csv").write_text("bad", encoding="ascii")
            with self.assertRaisesRegex(ValueError, "summary does not match"):
                report.pilot_pairs([(a, b)])

    def test_repacked_pilot_cannot_count_twice(self):
        design = dict(runs=1, samples=3, native=False, fast=False)
        rows = self.samples()
        summary = pilot_results.summary_bytes(pilot_results.summarize(rows, **design))
        with tempfile.TemporaryDirectory() as tmp:
            pair = repack(tmp, pilot_results.HEADER, rows)
            for folder in pair:
                digest = pilot_results.checksum(folder / "samples.csv.gz")
                info = dict(design=design, sample_sha256=digest)
                (folder / "study.json").write_text(json.dumps(info), encoding="ascii")
                (folder / "summary.csv").write_bytes(summary)
            with self.assertRaisesRegex(ValueError, "same samples"):
                pilot_results.compare(*pair)

    def test_tenfold_budget_pairs_stage_costs_with_the_original_sample(self):
        # Removing the median writer and reader from the median total would
        # incorrectly give 19 ns. Paired residuals are 8, 9 and 19 ns.
        stages = [(0, 12, 12, 1, 0, 21), (0, 1, 1, 11, 0, 21), (0, 1, 1, 1, 0, 21)]
        rows = [
            (*row[:7], *stages[row[5]]) if row[4] == "general" else row
            for row in self.samples()
        ]
        result = pilot_results.summarize(
            rows, runs=1, samples=3, native=False, fast=False
        )
        for row in result:
            if row["route"] == "general":
                self.assertEqual(row["other_us"], "0.0090")
                self.assertEqual(row["zero_codec_ge10_runs"], 1)
                self.assertEqual(row["at_least_10x_runs"], 0)
            elif row["route"] == "pipe":
                self.assertEqual(row["zero_codec_ge10_runs"], "")

    def test_same_state_results_require_every_route_and_consistent_stage_times(self):
        rows = self.samples()
        cases = pilot_results.scenarios()
        result = pilot_results.summarize(
            rows, runs=1, samples=3, native=False, fast=False
        )
        matches = [item for item in result if item["route"] == "general"]
        self.assertEqual(len(matches), len(cases))
        self.assertEqual(result[0]["route"], "pipe")
        self.assertEqual(result[0]["vs_json"], "")
        self.assertEqual(result[0]["median_us"], "0.0050")
        self.assertEqual(matches[0]["vs_json_basic"], "10.0000")
        self.assertEqual(matches[0]["vs_orjson"], "")
        self.assertTrue(all(item["vs_json"] == "10.0000" for item in matches))
        for damaged in (
            rows[:-1],
            [*rows, rows[0]],
            [(*rows[0][:-1], 1), *rows[1:]],
            [(*rows[0][:6], 17, *rows[0][7:]), *rows[1:]],
        ):
            with self.assertRaises(ValueError):
                pilot_results.summarize(
                    damaged, runs=1, samples=3, native=False, fast=False
                )


class RefreshEvidence(unittest.TestCase):
    @staticmethod
    def observations():
        from tools import refresh_results as study

        rows = []
        for run in (1, 2):
            for n, task, route in study.cases(native=True, fast=True):
                event, policy = task.split(".")
                # Same bytes on both hosts. Deltas use the same row layout
                # regardless of the layout of the retained full page.
                fmt = route.split("-")[-1]
                size = n * (77 if fmt == "compact" else 120) + 40
                origin = 900000 + size
                if event in ("repeat", "replace"):
                    data = size
                    stamp = origin + int(event == "replace")
                else:
                    data = 96 + 32 * study.changes(n, event)
                    stamp = 2000 + data
                for sample in range(3):
                    read = {
                        "json": 60,
                        "orjson": 40,
                        "msgspec": 30,
                        "msgpack": 20,
                        "v8": 10,
                    }.get(fmt, 2 if sample < 2 else 4)
                    if policy == "scan":
                        read *= 16
                    rows.append(
                        [
                            run,
                            n,
                            task,
                            route,
                            sample,
                            size,
                            origin,
                            data,
                            stamp,
                            200 * run,
                            100 * run,
                            read * run,
                        ]
                    )
        return rows

    @staticmethod
    def summarize(rows):
        from tools import refresh_results as study

        return study.summarize(rows, runs=2, samples=3, native=True, fast=True)

    def test_reports_control_preparation_and_rescan_separately(self):
        rows = self.observations()
        summary = self.summarize(rows)
        self.assertEqual(len(summary) * 6, len(rows))
        by_case = {(r["rows"], r["task"], r["route"]): r for r in summary}
        item = by_case[500, "one.adjust", "native-general"]
        self.assertEqual(item["changes"], 1)
        self.assertEqual(item["bytes"], 128)
        self.assertEqual(float(item["vs_scan"]), 16)
        self.assertEqual(float(item["vs_best"]), 10)
        self.assertEqual(float(item["vs_best_json"]), 15)
        self.assertEqual(float(item["p95_vs_best"]), 5)
        self.assertEqual(item["median_ge10"], 1)
        self.assertEqual(item["p95_ge10"], 0)
        self.assertEqual(float(item["prepare_us"]), 0.3)
        self.assertEqual(float(item["write_us"]), 0.15)
        self.assertEqual(float(item["median_us"]), 0.003)
        self.assertLess(float(item["combined_vs_best"]), 1.2)
        self.assertEqual(float(by_case[500, "one.adjust", "js-general"]["vs_best"]), 5)
        for task in ("repeat.adjust", "empty.adjust"):
            self.assertEqual(by_case[500, task, "js-json"]["changes"], 0)
        self.assertEqual(by_case[500, "all.scan", "py-json"]["changes"], 500)

    @classmethod
    def checked_observations(cls):
        from tools import refresh_results as study

        rows = cls.observations()
        for row in rows.copy():
            if study.encoding(row[3]) in ("json", "msgpack", "v8"):
                other = row.copy()
                other[3] += ".checked"
                other[10] *= 20
                rows.append(other)
        return rows

    def test_retention_probe_measures_the_same_history(self):
        def collect(*flags):
            output = subprocess.check_output(
                [
                    sys.executable,
                    "-B",
                    "-S",
                    package.ROOT / "tools/retained.py",
                    "--rows",
                    "128",
                    *flags,
                ],
                cwd=package.ROOT,
            )
            return json.loads(output)

        flat, shared = collect(), collect("--sparse")
        self.assertFalse(flat["sparse"])
        self.assertTrue(shared["sparse"])
        self.assertEqual(flat["packets_sha256"], shared["packets_sha256"])
        for record in (flat, shared):
            self.assertEqual(record["backend"], "portable")
            self.assertEqual(record["rows"], 128)
            self.assertEqual(record["changes"], 64)
            self.assertGreater(record["initial_bytes"], 0)
            self.assertGreater(record["history_bytes"], 0)

    def test_flat_and_sparse_control_snapshots_keep_prior_revisions(self):
        with patch.object(sys, "path", [str(package.ROOT / "pilot"), *sys.path]):
            from refresh_controls import Reference

        initial = [{"stock": i} for i in range(200)]
        changed = [(i, {"stock": -i}) for i in (1, 63, 64, 65, 199)]
        target = initial.copy()
        for i, row in changed:
            target[i] = row
        packets = {
            b"first": dict(stream=81, revision=1, rows=initial),
            b"delta": dict(stream=81, revision=2, base=1, count=200, changes=changed),
            b"same": dict(stream=81, revision=3, base=2, count=200, changes=[]),
            b"full": dict(
                stream=81,
                revision=4,
                base=3,
                count=200,
                changes=list(enumerate(initial)),
            ),
        }

        def allow(*args):
            return True

        def decline(prior, candidate, positions):
            for page in (prior, candidate):
                with self.assertRaises(TypeError):
                    iter(page)
                with self.assertRaises(AttributeError):
                    page.revision = 99
                with self.assertRaises(AttributeError):
                    page.stream = 88
                page.copy_rows(0, 1)[0]["stock"] = 999
            return False

        for sparse in (False, True):
            receiver = Reference(81, lambda packet, _: packets[packet], sparse=sparse)
            old = receiver.accept(b"first", allow, False)
            for indices in ((True,), (-1,), (200,), (63, 63), (64, 63), (1, 64, 64)):
                packets[b"bad"] = dict(
                    packets[b"delta"], changes=[(i, initial[0]) for i in indices]
                )
                with self.assertRaises(ValueError):
                    receiver.accept(b"bad", allow, True)
            with self.assertRaises(ValueError):
                receiver.accept(b"delta", decline, True)
            self.assertIs(receiver.accept(b"first", allow, False), old)
            self.assertEqual(old.copy_rows(), initial)
            new = receiver.accept(b"delta", allow, True)
            self.assertEqual(new.copy_rows(63, 66), target[63:66])
            self.assertEqual(new.copy_rows(199, 200), target[-1:])
            new.copy_rows(199, 200)[0].clear()
            self.assertEqual(receiver.accept(b"same", allow, True).copy_rows(), target)
            self.assertEqual(receiver.accept(b"full", allow, True).copy_rows(), initial)
            self.assertEqual(old.copy_rows(), initial)
            self.assertEqual(new.copy_rows(), target)
            for start, stop in ((0, 201), (-1, 1), (3, 2), (True, 3)):
                with self.assertRaises(ValueError):
                    new.copy_rows(start, stop)

    @classmethod
    def sparse_observations(cls):
        records = cls.checked_observations()
        for row in records:
            # Distinguish real wire formats and streams in this synthetic
            # archive. Compact and General share their application deltas.
            name = row[3].split("-")[1].removesuffix(".checked")
            fmt = {"compact": 1, "general": 2, "msgpack": 3, "v8": 4}.get(name, 5)
            row[6] += (10 * row[1] + fmt) * 1_000_000_000
            if fmt == 1 and row[2].split(".")[0] not in ("repeat", "replace"):
                fmt = 2
            row[8] += (10 * row[1] + fmt) * 1_000_000_000
            row.append(row[0] * 71)
        for row in records.copy():
            route = row[3].removesuffix(".checked")
            if row[1] < 128 or route.startswith("js-"):
                continue
            other = row.copy()
            other[3] = row[3].replace(route, route + ".sparse")
            if route == "py-msgspec":
                other[11] //= 5
            records.append(other)
        return records

    def test_sparse_and_flat_controls_compete_without_changing_the_wire(self):
        from tools import refresh_results as study

        data = self.sparse_observations()

        def score():
            return study.summarize_sparse(
                data, runs=2, samples=3, native=True, fast=True
            )

        results = score()
        table = {(r["rows"], r["task"], r["route"]): r for r in results}
        self.assertNotIn((16, "one.adjust", "py-general.sparse"), table)
        self.assertNotIn((500, "one.adjust", "js-json.sparse"), table)
        self.assertEqual(float(table[16, "one.adjust", "py-general"]["vs_best"]), 10)
        for name in ("native-general", "native-general.sparse", "py-compact.sparse"):
            entry = table[500, "one.adjust", name]
            self.assertEqual(float(entry["vs_best"]), 3)
            self.assertEqual(float(entry["vs_checked"]), 3)
            self.assertEqual(float(entry["vs_fastest"]), 3)
            self.assertEqual(float(entry["p95_vs_fastest"]), 1.5)
            self.assertEqual(entry["bytes"], 128)
        self.assertEqual(
            table[500, "one.adjust", "py-orjson.sparse"]["writer_input"], "trusted"
        )
        self.assertEqual(
            table[500, "one.adjust", "py-msgpack.sparse.checked"]["writer_input"],
            "checked",
        )
        self.assertEqual(float(entry["copy_us"]), 0.1065)
        # Copying is separately timed and excluded from the delivery clock.
        self.assertEqual(float(entry["with_setup_us"]), 0.453)
        data[-1][-1] = 0
        with self.assertRaisesRegex(ValueError, "sample"):
            score()
        data[-1][-1] = data[-1][0] * 71
        # Even a consistent substitution is invalid if the payload belongs
        # to another stream, wire format or event.
        selected = [
            r
            for r in data
            if r[1] == 500 and r[2].startswith("one.") and r[3].startswith("py-msgpack")
        ]
        original = selected[0][7:9]
        for other in (
            (500, "empty.scan", "py-msgpack"),
            (200, "one.adjust", "py-msgpack"),
            (500, "one.scan", "py-msgspec"),
        ):
            with self.subTest(substitution=other):
                signature = next(r[7:9] for r in data if tuple(r[1:4]) == other)
                for r in selected:
                    r[7:9] = signature
                with self.assertRaisesRegex(ValueError, "payload"):
                    score()
            for r in selected:
                r[7:9] = original
        # A different seed or replacement is never a storage improvement.
        for k in (6, 8):
            data[-1][k] += 1
            with self.assertRaisesRegex(ValueError, "payload"):
                score()
            data[-1][k] -= 1
        data.pop()
        with self.assertRaisesRegex(ValueError, "incomplete"):
            score()

    def test_replayed_copy_clock_fails_even_if_all_other_clocks_change(self):
        from tools import refresh_results as study

        rows = self.sparse_observations()
        seen = set()

        def score():
            study.summarize_sparse(
                rows, runs=2, samples=3, native=True, fast=True, seen=seen
            )

        score()
        for row in rows:
            for i in (9, 10, 11):
                row[i] *= 3
        with self.assertRaisesRegex(ValueError, "same samples"):
            score()

    def test_trusted_and_checked_writers_keep_the_same_wire_and_separate_scores(self):
        from tools import refresh_results as study

        rows = self.checked_observations()

        def report():
            return study.summarize_checked(
                rows, runs=2, samples=3, native=True, fast=True
            )

        summary = report()
        item = next(
            r
            for r in summary
            if r["route"] == "native-general" and r["task"] == "one.adjust"
        )
        self.assertEqual(item["write_median_ge10"], 0)
        self.assertEqual(item["write_checked_median_ge10"], 1)
        self.assertEqual(float(item["write_vs_checked"]), 20)
        self.assertEqual(float(item["vs_checked"]), 10)
        self.assertEqual(float(item["p95_vs_checked"]), 5)
        self.assertEqual(item["combined_checked_median_ge10"], 1)
        self.assertEqual(item["with_setup_checked_median_ge10"], 0)
        self.assertEqual(item["writer_input"], "checked")
        rows[-1][8] += 1
        with self.assertRaisesRegex(ValueError, "payload"):
            report()
        rows.pop()
        with self.assertRaisesRegex(ValueError, "incomplete"):
            report()

    def test_rejects_missing_cells_disagreement_and_substituted_samples(self):
        from tools import refresh_results as study

        rows = self.observations()
        for field in (1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11):
            damaged = rows[0].copy()
            damaged[field] = (
                "wrong"
                if field in (2, 3)
                else (damaged[field] + 1 if 5 <= field <= 8 else 0)
            )
            if field == 4:
                damaged[field] = 1
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.summarize([damaged, *rows[1:]])
        with self.assertRaises(ValueError):
            self.summarize(rows[:-1])
        with self.assertRaises(ValueError):
            self.summarize([*rows, rows[0]])
        summary = self.summarize(rows)
        with self.assertRaisesRegex(ValueError, "differ"):
            study.compare(summary, [dict(summary[0], fingerprint="1"), *summary[1:]])
        for r in rows:
            if r[0] == 2 and r[3].startswith("js-"):
                for i in (9, 10, 11):
                    r[i] //= 2
        with self.assertRaisesRegex(ValueError, "same samples"):
            self.summarize(rows)

    def test_refresh_archive_requires_its_inputs_and_distinct_timings(self):
        from tools import refresh_results as study

        records = self.observations()
        with tempfile.TemporaryDirectory() as tmp:
            folders = repack(tmp, study.HEADER, records)
            for folder in folders:
                info = dict(
                    study="refresh",
                    packages=True,
                    clients="a" * 64,
                    warmups=4,
                    design=dict(runs=2, samples=3, native=True, fast=True),
                    inputs={n: "a" * 64 for n in study.inputs(True)},
                    extra={"orjson": "3", "msgspec": "1"},
                    sample_sha256=pilot_results.checksum(folder / "samples.csv.gz"),
                )
                (folder / "study.json").write_text(json.dumps(info))
                (folder / "summary.csv").write_bytes(
                    pilot_results.summary_bytes(self.summarize(records))
                )
                pilot_results.verify(folder)
            with self.assertRaisesRegex(ValueError, "same samples"):
                pilot_results.compare(*folders)
            del info["inputs"]["refresh.mjs"]
            (folder / "study.json").write_text(json.dumps(info))
            with self.assertRaisesRegex(ValueError, "metadata"):
                pilot_results.verify(folder)


class ColumnEvidence(unittest.TestCase):
    @staticmethod
    def fixture():
        from tools import column_results

        rows = []
        for run in (1, 2):
            for n, task, route in column_results.cases(True, True):
                value = {"json": 90, "orjson": 30, "msgspec": 20, "msgpack": 10}.get(
                    route, 3
                )
                for sample in range(3):
                    if route == "native-packed":
                        value = 1 if task.endswith(".ready") and sample != 2 else 2
                    size = 840 if task.startswith("key.") else 1016
                    rows.append(
                        [run, n, task, route, sample, size, 1234, 800, run * value]
                    )
        return rows

    def summary(self, rows):
        from tools import column_results

        return column_results.summarize(rows, runs=2, samples=3, native=True, fast=True)

    def test_starting_representation_and_fastest_matched_control(self):
        from tools import column_results

        summary = self.summary(self.fixture())
        self.assertEqual(len(summary), 180)
        for r in summary:
            if r["route"] == "native-packed":
                ready = r["task"].endswith(".ready")
                self.assertEqual(r["median_ge10"], int(ready))
                self.assertEqual(r["p95_ge10"], 0)
                self.assertEqual(float(r["vs_best_json"]), 20 if ready else 10)
                self.assertEqual(float(r["vs_best"]), 10 if ready else 5)
        with self.assertRaisesRegex(ValueError, "differ"):
            column_results.compare(
                summary, [*summary[:-1], dict(summary[-1], bytes=4001)]
            )

    def test_completeness_equal_frames_and_independent_runs(self):
        records = self.fixture()
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.summary(records + records[:1])
        with self.assertRaisesRegex(ValueError, "incomplete"):
            self.summary(records[:-1])
        for i in (5, 6, 7, 8):
            bad = self.fixture()
            for row in bad:
                if row[3] == "native-packed" and row[2] == "stock.ready":
                    row[i] = 0 if i == 8 else row[i] + 1
            with self.assertRaises(ValueError):
                self.summary(bad)
        for row in records:
            row[-1] //= row[0]
        with self.assertRaisesRegex(ValueError, "same samples"):
            self.summary(records)

    def test_two_runtime_controls_and_cross_client_bytes(self):
        from tools import column_results

        records = self.fixture()
        for run in (1, 2):
            for n, task, route in column_results.cases(True, True, include_js=True):
                if not route.startswith("js-"):
                    continue
                value = {"js-json": 50, "js-v8": 40, "js-columnar": 24}.get(route, 4)
                for sample in range(3):
                    size = 840 if task.startswith("key.") else 1016
                    records.append(
                        [run, n, task, route, sample, size, 1234, 800, run * value]
                    )

        def report(rows):
            return column_results.summarize(
                rows, runs=2, samples=3, native=True, fast=True, include_js=True
            )

        summary = report(records)
        self.assertEqual(len(summary), 280)
        with tempfile.TemporaryDirectory() as tmp:
            folder, _ = repack(tmp, column_results.HEADER, records)
            info = dict(
                study="columns-v2",
                warmups=4,
                packages=True,
                clients="0" * 64,
                extra={"orjson": "3", "msgspec": "0"},
                design=dict(runs=2, samples=3, native=True, fast=True),
                inputs={n: "a" * 64 for n in column_results.client_inputs(True)},
                sample_sha256=pilot_results.checksum(folder / "samples.csv.gz"),
            )
            metadata = folder / "study.json"
            metadata.write_text(json.dumps(info), encoding="ascii")
            (folder / "summary.csv").write_bytes(pilot_results.summary_bytes(summary))
            pilot_results.verify(folder)
            for missing in (
                "columns.mjs",
                "key.ts",
                "sampling.mjs",
                "column-rows.json",
            ):
                inputs = info["inputs"].copy()
                del inputs[missing]
                metadata.write_text(
                    json.dumps(dict(info, inputs=inputs)), encoding="ascii"
                )
                with self.assertRaisesRegex(ValueError, "metadata"):
                    pilot_results.verify(folder)
            info["study"] = "columns"
            info["inputs"] = {n: "a" * 64 for n in column_results.inputs(True)}
            info["design"]["include_js"] = True
            metadata.write_text(json.dumps(info), encoding="ascii")
            with self.assertRaisesRegex(ValueError, "design"):
                pilot_results.verify(folder)
        for row in summary:
            if row["route"] == "js-packed":
                self.assertEqual(row["median_ge10"], 1)
                self.assertEqual(float(row["vs_best"]), 10)
                self.assertEqual(float(row["vs_best_json"]), 12.5)
                self.assertEqual(float(row["vs_v8"]), 10)
                self.assertEqual(float(row["vs_columnar_rows"]), 6)
                self.assertEqual(row["vs_msgpack"], "")
            elif row["route"] == "native-packed":
                self.assertEqual(row["vs_v8"], "")
                self.assertIn(float(row["vs_msgpack"]), (5, 10))
            elif row["route"] in ("js-copy", "js-json", "js-v8"):
                self.assertEqual(row["median_ge10"], "")
        with self.assertRaisesRegex(ValueError, "incomplete"):
            report(self.fixture())
        for route in ("js-packed", "js-general", "js-compact", "js-json", "js-copy"):
            bad = [row.copy() for row in records]
            for row in bad:
                if row[3] == route:
                    row[6] += 1
            with self.assertRaisesRegex(ValueError, "payload"):
                report(bad)
        for row in records:
            if row[3].startswith("js-"):
                row[-1] //= row[0]
        with self.assertRaisesRegex(ValueError, "same samples"):
            report(records)

    @staticmethod
    def checked_observations():
        from tools import column_results as study

        rows = []
        for n, task, route in study.cases(True, True, include_js=True):
            size = 840 if task.startswith("key.") else 1016
            control = route in (*study.CONTROLS, *study.JS_CONTROLS)
            rows.append([1, n, task, route, 0, size, 123, 800, 9 if control else 1])
            if control:
                rows.append([1, n, task, route + ".checked", 0, size, 123, 800, 10])
        return rows

    def test_checked_columns_require_both_controls_on_both_hosts(self):
        from tools import column_results as study

        rows = self.checked_observations()

        def report():
            return study.summarize_checked(
                rows, runs=1, samples=1, native=True, fast=True
            )

        summary = report()
        self.assertEqual(len(summary), 400)
        for item in summary:
            route = item["route"]
            if route.endswith("-packed"):
                self.assertEqual(item["writer_input"], "checked")
                self.assertEqual(item["median_ge10"], 0)
                self.assertEqual(item["checked_median_ge10"], 1)
                self.assertEqual(item["checked_p95_ge10"], 1)
                self.assertEqual(float(item["vs_checked"]), 10)
            elif route.endswith(".checked"):
                self.assertEqual(item["checked_median_ge10"], "")
                self.assertEqual(item["median_ge10"], "")
            elif route in (*study.CONTROLS, *study.JS_CONTROLS):
                self.assertEqual(item["writer_input"], "trusted")
        i = next(i for i, row in enumerate(rows) if row[3] == "js-v8.checked")
        rows[i][6] += 1
        with self.assertRaisesRegex(ValueError, "payload"):
            report()
        rows.pop(i)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            report()

    def test_archives_bind_readers_and_require_every_producer_input(self):
        from tools import column_results

        records = self.fixture()
        with tempfile.TemporaryDirectory() as tmp:
            folders = repack(tmp, column_results.HEADER, records)
            for folder in folders:
                info = dict(
                    study="columns",
                    warmups=4,
                    packages=True,
                    clients="0" * 64,
                    extra={"orjson": "3", "msgspec": "0"},
                    design=dict(runs=2, samples=3, native=True, fast=True),
                    inputs={n: "a" * 64 for n in column_results.inputs(True)},
                    sample_sha256=pilot_results.checksum(folder / "samples.csv.gz"),
                )
                (folder / "study.json").write_text(json.dumps(info), encoding="ascii")
                (folder / "summary.csv").write_bytes(
                    pilot_results.summary_bytes(self.summary(records))
                )
                pilot_results.verify(folder)
            with self.assertRaisesRegex(ValueError, "cannot count twice"):
                pilot_results.compare(*folders)
            del info["inputs"]["columns.py"]
            (folder / "study.json").write_text(json.dumps(info), encoding="ascii")
            with self.assertRaises(ValueError):
                pilot_results.verify(folder)


class ForwardingEvidence(unittest.TestCase):
    def fixture(self):
        # Two independent timings expose a win against standard JSON that
        # misses against the optimized control or at the tail.
        from tools import forward_results

        rows = []
        controls = forward_results.routes(native=True, fast=True)
        for run in (1, 2):
            for shape, count in forward_results.scenarios():
                for task in forward_results.tasks(shape):
                    for route in controls:
                        unit = {
                            "py-json": 50,
                            "py-orjson": 20,
                            "py-msgspec": 12,
                            "js-json": 22,
                            "py-general": 7,
                        }.get(route, 1)
                        if task == "prepare":
                            unit *= 15
                        if task.startswith("fresh"):
                            unit *= 6
                        kept = 50000 if task in ("prepare", "capture") else 0
                        for sample in range(3):
                            tail = 2 if route == "native-compact" and sample == 2 else 1
                            rows.append(
                                (
                                    run,
                                    count,
                                    f"{shape}.{task}",
                                    route,
                                    sample,
                                    40000,
                                    12345,
                                    kept,
                                    run * unit * tail,
                                )
                            )
        return rows

    def report(self, rows):
        from tools import forward_results

        return forward_results.summarize(
            rows, runs=2, samples=3, native=True, fast=True
        )

    def test_paired_ratios_do_not_mix_runtimes_or_ignore_the_tail(self):
        summary = self.report(self.fixture())

        def find(route):
            return next(
                r
                for r in summary
                if r["route"] == route
                and r["task"] == "stock.window"
                and r["rows"] == 500
            )

        native = find("native-compact")
        self.assertEqual(float(native["vs_best_json"]), 12)
        self.assertEqual(float(native["p95_vs_best_json"]), 6)
        self.assertEqual((native["median_ge10"], native["p95_ge10"]), (1, 0))
        self.assertEqual(float(find("js-general")["vs_best_json"]), 22)
        self.assertEqual(find("py-general")["median_ge10"], 0)
        self.assertEqual(native["payback_reads"], 3)
        self.assertEqual(float(native["vs_fresh"]), 6)
        self.assertEqual(float(native["p95_vs_fresh"]), 6)

    def test_missing_measurements_reused_trials_and_changed_bytes_fail(self):
        rows = self.fixture()
        for bad in (
            rows[1:],
            [*rows, rows[-1]],
            [(*row[:-1], row[-1] // row[0]) for row in rows],
        ):
            with self.assertRaises(ValueError):
                self.report(bad)
        for index, value in (
            (1, 2),
            (3, "unknown"),
            (5, 0),
            (6, 12346),
            (7, -1),
            (8, 0),
        ):
            with self.subTest(column=index), self.assertRaises(ValueError):
                entry = list(rows[0])
                entry[index] = value
                self.report([tuple(entry), *rows[1:]])

    def test_rejects_undercharged_batches_and_repeated_js_only(self):
        rows = self.fixture()
        for bad in (
            [(*r[:7], r[5], r[8]) if r[7] else r for r in rows],
            [(*r[:-1], r[-1] // r[0]) if r[3].startswith("js-") else r for r in rows],
        ):
            with self.assertRaises(ValueError):
                self.report(bad)

    def test_comparison_rechecks_inputs_raw_processes_and_summaries(self):
        from tools import forward_results

        rows = self.fixture()
        with tempfile.TemporaryDirectory() as tmp:
            folders = repack(tmp, forward_results.HEADER, rows)
            for path in folders:
                info = dict(
                    study="forward",
                    version="0.3.0",
                    warmups=4,
                    packages=True,
                    clients="0" * 64,
                    extra={"orjson": "3", "msgspec": "0"},
                    design=dict(runs=2, samples=3, native=True, fast=True),
                    inputs={name: "a" * 64 for name in forward_results.inputs(True)},
                    sample_sha256=pilot_results.checksum(path / "samples.csv.gz"),
                )
                (path / "study.json").write_text(json.dumps(info), encoding="ascii")
                (path / "summary.csv").write_bytes(
                    pilot_results.summary_bytes(self.report(rows))
                )
                pilot_results.verify(path)
            with self.assertRaisesRegex(ValueError, "cannot count twice"):
                pilot_results.compare(*folders)
            del info["inputs"]["fixture.json"]
            (path / "study.json").write_text(json.dumps(info), encoding="ascii")
            with self.assertRaises(ValueError):
                pilot_results.verify(path)

    def test_consistent_but_different_outputs_fail_across_backends(self):
        rows = self.fixture()
        bad = [(*r[:6], 789, *r[7:]) if r[3] == "js-compact" else r for r in rows]
        with self.assertRaises(ValueError):
            self.report(bad)


class BatchingEvidence(unittest.TestCase):
    @staticmethod
    def observations():
        rows = []
        for count, initial, width in (
            (1, 1, 1),
            (16, 1, 1),
            (16, 16, 16),
            (200, 1, 1),
            (200, 16, 16),
            (200, 16, 184),
            (200, 200, 200),
        ):
            calls = 1 + (count - initial + width - 1) // width
            for name, cost in (("json", 20), ("general", 10)):
                for i in range(3):
                    size = count * 100 + 200 * calls
                    total = 16 * cost if width == 1 else cost
                    rows.append(
                        (
                            1,
                            count,
                            initial,
                            width,
                            name,
                            i,
                            calls,
                            size,
                            size + 36 * calls,
                            4,
                            7,
                            total,
                        )
                    )

        return rows

    def test_comparisons_separate_batching_and_codec_effects(self):
        from tools import batch_results

        rows = self.observations()

        def report(data):
            return batch_results.summarize(
                data, runs=1, samples=3, native=True, fast=False
            )

        summary = report(rows)
        self.assertEqual(len(summary), 14)
        split = next(x for x in summary if x["chunk"] == 184)
        self.assertEqual((split["initial"], split["calls"]), (16, 2))
        last = next(
            x
            for x in summary
            if x["rows"] == 200 and x["chunk"] == 16 and x["route"] == "general"
        )
        self.assertEqual(last["calls"], 13)
        self.assertEqual(last["vs_serial"], "16.0000")
        self.assertEqual(last["vs_json"], "2.0000")
        self.assertEqual(last["serial_ge10"], 1)
        self.assertEqual(last["median_ge10"], 0)
        self.assertEqual(last["serial_ge10_runs"], 1)
        for damaged in (rows[:-1], [*rows, rows[0]]):
            with self.assertRaises(ValueError):
                report(damaged)
        for index, value in (
            (2, 0),
            (6, 2),
            (7, -1),
            (8, 4),
            (9, 9),
            (10, 500),
            (11, 1),
        ):
            changed = list(rows[0])
            changed[index] = value
            with self.subTest(index=index), self.assertRaises(ValueError):
                report([tuple(changed), *rows[1:]])


class ClientReport(unittest.TestCase):
    @staticmethod
    def archive(path, study, rows, scale):
        from tools import batch_results

        if study == "batch":
            header, compute = batch_results.HEADER, batch_results.summarize
            design = dict(native=True, fast=False, runs=1, samples=3)
            info = dict(study=study, design=design)
        else:
            results, files, compute = pilot_results.ARCHIVES[study]
            header = pilot_results.writer_header(study)
            single = study == "columns-v3"
            design = dict(
                native=True,
                fast=True,
                runs=1 if single else 2,
                samples=1 if single else 3,
            )
            info = dict(
                study=study,
                design=design,
                inputs={key: "a" * 64 for key in files(True)},
            )
        scaled = [
            tuple(
                value * scale if field == "ns" or field.endswith("_ns") else value
                for value, field in zip(row, header, strict=True)
            )
            for row in rows
        ]
        return save_pilot_archive(path, info, header, scaled, compute)

    def pair(self, root, study, records):
        return tuple(
            self.archive(root / f"{study}-{i}", study, records, i) for i in (1, 3)
        )

    def test_pilot_command_validates_the_pair_before_creating_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            a, b = self.pair(root, "batch", BatchingEvidence.observations())
            output = root / "pass.html"
            args = [
                sys.executable,
                "-B",
                "-S",
                package.ROOT / "tools/report.py",
                "--pilot-pair",
                a,
                b,
                "--output",
            ]
            subprocess.run([*args, output], cwd=root, check=True, capture_output=True)
            body = output.read_text(encoding="utf8")
            self.assertIn('"title":"Paging"', body)
            self.assertNotIn(root.name, body)
            self.assertNotIn("sample_sha256", body)
            info = pilot_results.metadata(b)
            info["design"]["runs"] += 1
            (b / "study.json").write_text(json.dumps(info), encoding="ascii")
            failure = root / "invalid.html"
            run = subprocess.run([*args, failure], cwd=root, capture_output=True)
            self.assertNotEqual(run.returncode, 0)
            self.assertIn(b"different designs", run.stderr)
            self.assertFalse(failure.exists())

    def test_batch_forwarding_and_columns_share_no_unmatched_control(self):
        from tools import report

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            groups = report.pilot_pairs(
                [
                    self.pair(root, "batch", BatchingEvidence.observations()),
                    self.pair(root, "forward", ForwardingEvidence().fixture()),
                    self.pair(
                        root, "columns-v3", ColumnEvidence.checked_observations()
                    ),
                ]
            )
        panels = {group["title"]: group for group in groups}
        self.assertEqual(len(panels), 5)
        self.assertIn("trust", panels["Forwarding · Python"]["note"])
        self.assertIn(".checked", panels["Column writers · Python"]["note"])
        self.assertTrue(all(group["quick"] for group in groups))
        split = next(
            r for r in panels["Paging"]["rows"] if r["task"] == "First 16, then 184"
        )
        self.assertIn("native", panels["Paging"]["note"])
        self.assertEqual(split["values"][0], [10, 10, 20472])
        item = next(
            r
            for r in panels["Forwarding · Python"]["rows"]
            if r["variant"] == "native-compact" and r["task"] == "stock.window"
        )
        self.assertEqual(item["controls"]["Fastest matched"][0]["gain"], [12, 6])
        self.assertNotIn("js-json", item["controls"])
        for group in ("Python", "TypeScript"):
            for r in panels["Column writers · " + group]["rows"]:
                self.assertFalse(r["variant"].endswith("copy"))
                controls = r["controls"]
                self.assertEqual(controls["Fastest matched"][1]["gain"], [9, 9])
                self.assertEqual(controls["Checked writers"][1]["gain"], [10, 10])
                self.assertEqual("js-v8" in controls, group == "TypeScript")

    def test_unscored_clocks_cannot_hide_replayed_processes(self):
        from tools import batch_results, column_results, refresh_results

        def duplicated(summarize, records, modified, **design):
            seen = set()
            summarize(records, seen=seen, **design)
            with (
                self.subTest(study=summarize),
                self.assertRaisesRegex(ValueError, "same samples"),
            ):
                summarize(modified, seen=seen, **design)

        rows = PilotEvidence().samples()
        duplicated(
            pilot_results.summarize,
            rows,
            [(*row[:-1], 8 if row[4] == "pipe" else row[-1]) for row in rows],
            native=False,
            fast=False,
            runs=1,
            samples=3,
        )
        rows = BatchingEvidence.observations()
        duplicated(
            batch_results.summarize,
            rows,
            [(*row[:-3], 5, *row[-2:]) for row in rows],
            native=True,
            fast=False,
            runs=1,
            samples=3,
        )
        rows = ColumnEvidence.checked_observations()
        duplicated(
            column_results.summarize_checked,
            rows,
            [(*r[:-1], r[-1] + int(r[3].endswith("copy"))) for r in rows],
            native=True,
            fast=True,
            runs=1,
            samples=1,
        )
        rows = RefreshEvidence.observations()
        # Every combined update replays, even though the components changed.
        duplicated(
            refresh_results.summarize,
            rows,
            [(*r[:-3], r[-3] + 1, r[-2] - 1, r[-1] + 1) for r in rows],
            native=True,
            fast=True,
            runs=2,
            samples=3,
        )

    def test_matching_profiles_must_still_identify_the_measured_build(self):
        from tools import report

        with tempfile.TemporaryDirectory() as tmp:
            pair = self.pair(Path(tmp), "batch", BatchingEvidence.observations())
            metadata = [pilot_results.metadata(p) for p in pair]
            for field in (
                "arch",
                "python",
                "node",
                "rustc",
                "platform",
                "profile",
                "version",
                "packages",
                "clients",
                "extra",
                "warmups",
            ):
                with self.subTest(field=field):
                    for path, info in zip(pair, metadata, strict=True):
                        partial = {k: v for k, v in info.items() if k != field}
                        (path / "study.json").write_text(
                            json.dumps(partial), encoding="ascii"
                        )
                    with self.assertRaisesRegex(ValueError, "metadata"):
                        report.pilot_pairs([pair])

    def test_legacy_archives_identify_the_source_policy_without_checked_writers(self):
        from tools import report

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            groups = report.pilot_pairs(
                [
                    self.pair(root, "columns", ColumnEvidence.fixture()),
                    self.pair(root, "refresh", RefreshEvidence.observations()),
                ]
            )
        self.assertEqual(len(groups), 11)
        for panel in groups:
            self.assertIn("trust", panel["note"])
            self.assertNotIn(".checked", panel["note"])
            self.assertNotIn("Checked writers", panel["rows"][0]["controls"])
            if "First load" in panel["title"] or "Approval" in panel["title"]:
                self.assertIn("exclude", panel["note"])

    def test_sparse_refresh_preserves_older_pairs_and_shows_all_controls(self):
        from tools import report

        self.assertEqual(pilot_results.WRITERS["refresh"].version, "refresh-v3")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            current = self.pair(
                root, "refresh-v3", RefreshEvidence.sparse_observations()
            )
            prior = self.pair(
                root, "refresh-v2", RefreshEvidence.checked_observations()
            )
            with self.assertRaises(ValueError):
                report.pilot_pairs([(current[0], prior[1])])
            with patch("sys.stdout", new_callable=io.StringIO) as output:
                panels = report.pilot_pairs([current])
            self.assertIn("matched refresh-v3 cases", output.getvalue())
        self.assertEqual(len(panels), 12)
        copy = next(p for p in panels if p["title"] == "Refresh · Copy rows · Python")
        self.assertEqual(copy["rows"][0]["values"][0], [106.5, 106.5, 0])
        panel = next(p for p in panels if p["title"] == "Refresh · Approval · Python")
        self.assertIn(".sparse", panel["note"])
        matches = {
            (r["n"], r["variant"]): r["controls"]
            for r in panel["rows"]
            if r["task"] == "one.adjust"
        }
        for mode in ("py-general", "py-general.sparse"):
            controls = matches[500, mode]
            self.assertIn("py-msgpack.sparse.checked", controls)
            self.assertIn("py-msgpack.checked", controls)
            self.assertEqual(controls["Fastest matched"][0]["gain"], [3, 1.5])
        self.assertNotIn("py-msgpack.sparse.checked", matches[16, "py-general"])

    def test_refresh_stages_use_their_own_bytes_clocks_and_policy(self):
        from tools import report

        with tempfile.TemporaryDirectory() as tmp:
            paths = self.pair(
                Path(tmp), "refresh-v2", RefreshEvidence.checked_observations()
            )
            panels = report.pilot_pairs([paths])
        self.assertEqual(len(panels), 10)

        def row(name):
            p = next(g for g in panels if g["title"] == f"Refresh · {name} · Python")
            return next(
                r
                for r in p["rows"]
                if r["task"] == "one.adjust"
                and r["n"] == 500
                and r["variant"] == "native-general"
            )

        self.assertEqual(row("First load")["values"][0], [300, 300, 60040])
        item = row("Approval")
        self.assertEqual(item["values"][0], [3, 6, 128])
        self.assertEqual(item["controls"]["Fastest matched"][0]["pass"], [True, False])
        self.assertEqual(
            row("Update writer")["controls"]["Checked writers"][1]["gain"], [20, 20]
        )
        self.assertEqual(row("Two deliveries")["values"][0], [453, 456, 60168])

    def test_pilot_pair_rejects_a_different_but_internally_valid_payload(self):
        from tools import report

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            records = ColumnEvidence.checked_observations()
            a = self.archive(root / "a", "columns-v3", records, 1)
            for record in records:
                record[6] += 1
            b = self.archive(root / "b", "columns-v3", records, 3)
            with self.assertRaisesRegex(ValueError, "different pilot"):
                report.pilot_pairs([(a, b)])


class ClientDistribution(unittest.TestCase):
    def test_client_packages_reject_changed_notices_even_with_valid_checksums(self):
        meta = f"custom_serializer-{client_packages.VERSION}.dist-info/"
        notices = client_packages.license_files(package.ROOT)
        for changed in (None, "wheel", "npm"):
            with self.subTest(changed=changed), tempfile.TemporaryDirectory() as tmp:
                folder = Path(tmp)
                files = {
                    "custom_serializer/__init__.py": b"",
                    "custom_serializer/py.typed": b"",
                    meta + "top_level.txt": b"custom_serializer",
                    meta + "METADATA": b"Name: custom-serializer",
                    meta + "WHEEL": b"Wheel-Version: 1.0",
                    **{meta + "licenses/" + k: v for k, v in notices.items()},
                }
                if changed == "wheel":
                    files[meta + "licenses/NOTICE.md"] = b"changed"
                record = meta + "RECORD"
                files[record] = client_packages.wheel_record(files, record)
                with zipfile.ZipFile(folder / client_packages.WHEEL, "w") as z:
                    for name, data in files.items():
                        z.writestr(name, data)
                members = {
                    "package.json": b'{"private":true,"license":"Apache-2.0"}',
                    "lib/index.js": b"",
                    "lib/index.d.ts": b"",
                    **notices,
                }
                if changed == "npm":
                    members["LICENSE"] = b"changed"
                write_test_tar(folder / client_packages.NPM, "package", members)
                sums = client_packages.checksums(folder, native=False)
                (folder / "SHA256SUMS").write_text(sums, encoding="ascii")
                if changed:
                    with self.assertRaisesRegex(ValueError, changed + " license"):
                        client_packages.verify_files(folder, native=False)
                else:
                    client_packages.verify_files(folder, native=False)

    def test_portable_wheel_is_identical_across_hosts(self):
        meta = f"custom_serializer-{client_packages.VERSION}.dist-info/"
        code = "custom_serializer/__init__.py"
        payload = b"unchanged = True\r\n"
        wheels = []
        for system, mode, newline in ((0, 0o100666, b"\r\n"), (3, 0o100644, b"\n")):
            raw, built = io.BytesIO(), io.BytesIO()
            with zipfile.ZipFile(raw, "w") as source:
                for name, data in (
                    (code, payload),
                    (meta + "METADATA", b"Name: custom-serializer" + newline),
                    (meta + "RECORD", b"old"),
                ):
                    entry = zipfile.ZipInfo(name)
                    entry.create_system, entry.external_attr = system, mode << 16
                    source.writestr(entry, data)
            with zipfile.ZipFile(raw) as source:
                client_packages.write_portable_wheel(source, built)
            with zipfile.ZipFile(built) as result:
                self.assertEqual(result.read(code), payload)
                self.assertEqual(
                    result.read(meta + "METADATA"), b"Name: custom-serializer\n"
                )
                self.assertTrue(
                    all(
                        e.create_system == 3 and e.external_attr >> 16 == 0o100644
                        for e in result.infolist()
                    )
                )
                client_packages.verify_record(result, meta + "RECORD")
            wheels.append(built.getvalue())
        self.assertEqual(*wheels)

    def test_wheel_record_must_match_all_contents(self):
        raw = io.BytesIO()
        record = "project.dist-info/RECORD"
        with zipfile.ZipFile(raw, "w") as archive:
            archive.writestr("empty", b"")
            archive.writestr(
                record,
                f"empty,sha256=47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU,0\n{record},,\n",
            )
        with zipfile.ZipFile(raw) as source:
            client_packages.verify_record(source, record)
        with zipfile.ZipFile(raw, "a") as archive:
            archive.writestr("extra", b"")
        with (
            zipfile.ZipFile(raw) as source,
            self.assertRaisesRegex(ValueError, "RECORD"),
        ):
            client_packages.verify_record(source, record)

    def test_native_build_uses_a_workspace_relative_core_with_the_same_inputs(self):
        root = client_packages.ROOT
        with tempfile.TemporaryDirectory() as work:
            stage = Path(work).resolve() / "native"
            client_packages.stage_native(root, stage)
            upstream = root / "bindings/native"
            package = tomllib.loads((upstream / "Cargo.toml").read_text("utf8"))
            staged = tomllib.loads((stage / "Cargo.toml").read_text("utf8"))
            core = (
                stage / staged["dependencies"]["custom-serializer"]["path"]
            ).resolve()
            self.assertTrue(core.is_relative_to(stage))
            self.assertEqual(staged["workspace"].pop("exclude"), [core.name])
            staged["dependencies"]["custom-serializer"]["path"] = "../.."
            self.assertEqual(staged, package)
            for name in ("Cargo.lock", "src/lib.rs", "pyproject.toml"):
                self.assertEqual(
                    (stage / name).read_text("utf8"),
                    (upstream / name).read_text("utf8"),
                )
            self.assertEqual(
                client_packages.license_files(stage),
                client_packages.license_files(root),
            )
            expected = {"Cargo.toml"} | {
                f.relative_to(root).as_posix() for f in (root / "src").rglob("*.rs")
            }
            actual = {
                f.relative_to(core).as_posix() for f in core.rglob("*") if f.is_file()
            }
            self.assertEqual(actual, expected)
            for name in actual:
                self.assertEqual(
                    (core / name).read_text("utf8"), (root / name).read_text("utf8")
                )

    def test_wheel_inventory_keeps_dependency_links_without_local_paths(self):
        root = "path+file:///work/Private%20Project/bindings/native#custom-serializer-native@0.2.0"
        core = "path+file:///work/Private%20Project#custom-serializer@0.2.0"
        external = "registry+https://index.crates.io/#pyo3@0.28.3"
        bom = {
            "metadata": {"component": {"bom-ref": root}},
            "components": [
                {
                    "bom-ref": core,
                    "purl": "pkg:cargo/custom-serializer@0.2.0?download_url=file:///work/Private%20Project",
                },
                {"bom-ref": external},
            ],
            "dependencies": [{"ref": root, "dependsOn": [core, external]}],
        }
        cleaned = client_packages.portable_inventory(json.dumps(bom).encode())
        self.assertNotIn(b"Private", cleaned)
        parsed = json.loads(cleaned)
        edge = parsed["dependencies"][0]
        self.assertEqual(edge["ref"], parsed["metadata"]["component"]["bom-ref"])
        self.assertEqual(
            edge["dependsOn"], [parsed["components"][0]["bom-ref"], external]
        )
        self.assertEqual(
            parsed["components"][0]["purl"], "pkg:cargo/custom-serializer@0.2.0"
        )

    def test_client_release_requires_only_its_exact_catalog(self):
        with tempfile.TemporaryDirectory() as work:
            directory = Path(work)
            with self.assertRaises(ValueError):
                client_packages.checksums(directory, native=False)
            for name in (client_packages.WHEEL, client_packages.NPM):
                (directory / name).write_bytes(b"example")
            text = client_packages.checksums(directory, native=False)
            self.assertIn(client_packages.WHEEL, text)
            with self.assertRaises(ValueError):
                client_packages.checksums(directory, native=True)
            (directory / "extra.whl").write_bytes(b"surplus")
            with self.assertRaises(ValueError):
                client_packages.checksums(directory, native=False)


class Conformance(unittest.TestCase):
    def test_supplemental_inputs_repeat_and_include_valid_frames_in_every_layout(self):
        fixtures = ["General 00", "Delta 01"]
        first = list(interop.supplemental(fixtures, batches=2))
        self.assertEqual(first, list(interop.supplemental(fixtures, batches=2)))
        self.assertEqual(len(first), 8 + 2 * 4 * 7)
        self.assertEqual(
            [case[1] for case in first[:8]], [bytes([1 << i]) for i in range(8)]
        )
        originals = [frame for _, frame, must_accept in first if must_accept]
        self.assertEqual([frame[4] for frame in originals], [1, 2, 3, 4] * 2)


class Evidence(unittest.TestCase):
    def test_columns_match_sources_and_reject_inconsistent_output(self):
        from tools import report

        records = []
        cases = list(bench.column_cases())
        self.assertEqual(len(cases), 150)
        for key in cases:
            model, count, op, codec = key
            ready = op.startswith("ready_")
            for index in range(51 if count == "4096" else 101):
                ns = {
                    "json": 500 if ready else 400,
                    "postcard": 200,
                    "general": 100,
                    "columnar": 125,
                }.get(codec, 50)
                size = {
                    "json": 260 if ready else 350,
                    "postcard": 73,
                    "general": 120,
                }.get(codec, 133)
                records.append(
                    [1, model, count, op, codec, size, bench.calls(key), index, ns]
                )
        rows = self.report(records)
        paired = bench.compare(rows, rows)
        self.assertEqual(paired["columns_ready", "all"], (30, 30, 30, 30))
        self.assertEqual(paired["columns_rows", "all"], (60, 0, 0, 0))
        ref = ("columns", "500", "rows_ledger", "columnar")
        for row in rows:
            if row["codec"] in ("typed", "template", "staged", "staged_reuse"):
                self.assertEqual(row["row_writer_x"], 2.5)
                self.assertEqual(row["row_writer_p95_x"], 2.5)
        for task, codec in (("rows_ledger", "staged"), ("ready_ledger", "typed")):
            controls = dict(
                report.controls(set(cases), ("columns", "500", task, codec))
            )
            self.assertIn(ref, controls.values())
            self.assertEqual(controls["JSON"], ("columns", "500", task, "json"))
        with self.assertRaisesRegex(ValueError, "incomplete"):
            self.report(records[:-1])
        for row in records:
            if row[3] == "ready_ledger" and row[4] == "typed":
                row[5] += 1
        with self.assertRaisesRegex(ValueError, "column"):
            self.report(records)

    def test_validation_gates_pair_equal_frames_without_charging_a_row_index_twice(
        self,
    ):
        records = []
        for key in bench.validation_cases():
            model, count, op, codec = key
            for index in range(51 if count == "4096" else 101):
                ns = {"json": 500, "postcard": 200, "general": 100}.get(codec, 50)
                size = {"json": 350, "postcard": 73}.get(codec, 133)
                records.append(
                    [1, model, count, op, codec, size, bench.calls(key), index, ns]
                )
        rows = self.report(records)
        self.assertEqual(len(rows), 112)
        paired = bench.compare(rows, rows)
        self.assertEqual(paired["validation", "all"], (80, 64, 64, 64))
        for row in rows:
            if row["codec"] == "check":
                self.assertEqual(row["typed_x"], 2)
                self.assertEqual(row["typed_p95_x"], 2)
                self.assertEqual(row["postcard_x"], 4)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            self.report(records[:-1])
        for row in records:
            if row[3] == "mixed" and row[4] == "check":
                row[5] += 1
        with self.assertRaisesRegex(ValueError, "validation"):
            self.report(records)

    def test_exclusive_gates_distinguish_prepared_patches_and_row_width_changes(self):
        records = []
        for key in bench.exclusive_cases():
            model, count, op, codec = key
            for index in range(51 if count == "4096" else 101):
                ns = 250 if codec == "json" else 200
                if op.startswith(("mutate_", "apply_")):
                    ns //= 10
                records.append(
                    [1, model, count, op, codec, 61, bench.calls(key), index, ns]
                )
        rows = self.report(records)
        self.assertEqual(len(rows), 304)
        paired = bench.compare(rows, rows)
        self.assertEqual(paired["exclusive_apply", "all"], (38, 0, 0, 0))
        self.assertEqual(paired["exclusive_mutate", "1"], (2, 0, 0, 0))
        for r in rows:
            if r["operation"].startswith(("mutate_", "apply_")):
                self.assertEqual(r["copy_x"], 10)
                self.assertEqual(r["copy_p95_x"], 10)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            self.report(records[:-1])
        for r in records:
            if r[3] == "apply_sparse_shift" and r[4] == "postcard":
                r[5] += 2
        with self.assertRaisesRegex(ValueError, "prepared"):
            self.report(records)

    def test_approval_report_uses_equal_batches_for_both_policies(self):
        from tools import report

        adjust = ("approval", "500", "adjust_1", "general")
        scan = ("approval", "500", "scan_1", "general")
        keys = set(bench.approval_cases())
        self.assertEqual(bench.calls(adjust), 96)
        for key in keys:
            if key[2].startswith("adjust_"):
                other = (*key[:2], key[2].replace("adjust_", "scan_"), key[3])
                self.assertEqual(bench.calls(key), bench.calls(other))
        controls = dict(report.controls(keys, adjust))
        self.assertEqual(controls["Full scan · same codec"], scan)
        self.assertEqual(controls["Postcard"], (*adjust[:3], "postcard"))
        self.assertNotIn("Full scan · same codec", dict(report.controls(keys, scan)))
        data = bench.ProcessTimes(
            {adjust: 213, scan: 213},
            {adjust: {1: 9600}, scan: {1: 96000}},
            {adjust: {1: 19200}, scan: {1: 191904}},
            {adjust: 101, scan: 101},
        )
        ratio = report.reference(data, adjust, scan)
        self.assertEqual(ratio["gain"], [10.0, 9.995])
        self.assertEqual(ratio["pass"], [True, False])

    def test_approval_evidence_pairs_both_policies_with_the_identical_delta(self):
        keys = list(bench.approval_cases())
        self.assertEqual(len(keys), 213)
        self.assertIn(("approval", "500", "adjust_4", "general"), keys)
        self.assertNotIn(("approval", "1", "scan_4", "json"), keys)
        records = []
        for key in keys:
            _, count, task, codec = key
            size = 200 if task == "load" else 156 + 40 * int(task.split("_")[1])
            ns = {"json": 100, "postcard": 20, "general": 10}[codec]
            for i in range(51 if count == "4096" else 101):
                records.append([1, *key, size, bench.calls(key), i, ns])
        rows = self.report(records)
        pairs = bench.compare(rows, rows)
        self.assertEqual(pairs["approval_load", "all"], (5, 5, 5, 5))
        for stage in ("write", "adjust", "scan"):
            self.assertEqual(pairs["approval_" + stage, "all"], (22, 22, 22, 22))
        with self.assertRaisesRegex(ValueError, "incomplete"):
            self.report(records[:-1])
        with self.assertRaisesRegex(ValueError, "missing or unexpected"):
            self.report([r for r in records if r[3] != "scan_4"])
        oversized = [
            [*row[:5], 524_289, *row[6:]]
            if row[2] == "500" and row[3].endswith("_1") and row[4] == "general"
            else row
            for row in records
        ]
        with self.assertRaisesRegex(ValueError, "packet"):
            self.report(oversized)
        for row in records:
            if row[3] == "adjust_1" and row[4] == "postcard":
                row[5] += 1
        with self.assertRaisesRegex(ValueError, "delta size"):
            self.report(records)

    def test_revision_evidence_requires_all_matching_delta_writers(self):
        records = []
        for key in bench.revision_cases():
            model, count, op, codec = key
            for i in range(51 if count == "4096" else 101):
                ns = 200 if codec == "json" else 100
                if op.startswith("select_"):
                    ns //= 10
                records.append(
                    [1, model, count, op, codec, 200, bench.calls(key), i, ns]
                )
        rows = self.report(records)
        self.assertEqual(len(rows), 84)
        paired = bench.compare(rows, rows)
        self.assertEqual(paired["revisions_select", "all"], (14, 0, 0, 0))
        self.assertTrue(
            all(
                r["same_codec_x"] == 10
                for r in rows
                if r["operation"].startswith("select_")
            )
        )
        with self.assertRaisesRegex(ValueError, "incomplete"):
            self.report(records[:-1])
        for r in records:
            if r[3] == "select_sparse" and r[4] == "postcard":
                r[5] += 1
        with self.assertRaisesRegex(ValueError, "prepared"):
            self.report(records)

    def test_prepared_and_fresh_pages_have_paired_controls_and_identical_lengths(self):
        rows = []
        for key in bench.page_cases():
            model, count, action, codec = key
            n = 51 if count == "4096" else 101
            for sample in range(n):
                ns = 100 if codec == "json" else 50
                if action.startswith(("select_", "replace_")):
                    ns //= 10
                rows.append(
                    [1, model, count, action, codec, 55, bench.calls(key), sample, ns]
                )
        report = self.report(rows)
        chosen = next(
            row
            for row in report
            if row["operation"] == "select_shuffled" and row["codec"] == "general"
        )
        self.assertEqual(chosen["speedup"], 2)
        self.assertEqual(chosen["same_codec_x"], 10)
        self.assertEqual(chosen["same_codec_p95_x"], 10)
        self.assertEqual(chosen["fresh_json_x"], 20)
        self.assertEqual(chosen["postcard_x"], 1)
        for row in rows:
            if row[3] == "select_shuffled" and row[4] == "general":
                row[5] += 1
        with self.assertRaisesRegex(ValueError, "prepared page"):
            self.report(rows)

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

    def write_study(self, folder, records):
        folder.mkdir()
        with gzip.open(folder / "samples.csv.gz", "wt", newline="") as out:
            w = csv.writer(out)
            w.writerow(
                "trial ownership rows operation codec bytes batch iteration ns".split()
            )
            w.writerows(records)
        (folder / "summary.csv").write_text(
            bench.csv_text(self.report(records)), encoding="ascii"
        )
        return folder

    def test_offline_report_keeps_exact_gates_and_checks_both_raw_studies(self):
        from tools import report

        def write(folder, json_ns, postcard_tail):
            records = list(self.samples())
            for row in records:
                row[-1] = {"json": json_ns, "postcard": 1000000}.get(row[4], 100000)
                if row[4] == "postcard" and row[-2] == 10:
                    row[-1] = postcard_tail
                if row[4] == "general" and row[-2] == 10:
                    row[-1] = 200000
            return self.write_study(folder, records)

        with tempfile.TemporaryDirectory() as root:
            a = write(Path(root) / "a", 1000000, 2000000)
            b = write(Path(root) / "b", 999999, 1999999)
            panels = report.pairs([(a, b)])
            rows = [row for p in panels for row in p["rows"]]
            self.assertEqual(len(rows), 74)
            self.assertTrue(all(panel["quick"] for panel in panels))
            self.assertTrue(all(row["samples"] == 11 for row in rows))
            self.assertFalse(
                any(r["variant"] in ("copy_frame", "clone_rows") for r in rows)
            )
            record = next(
                r for r in rows if r["variant"] == "general" and r["task"] == "write"
            )
            self.assertEqual(record["values"], [[100000, 200000, 1000]] * 2)
            reference = record["controls"]
            self.assertEqual(reference["JSON"][0]["pass"], [True, False])
            self.assertEqual(reference["JSON"][1]["pass"], [False, False])
            self.assertEqual(reference["Postcard"][0]["pass"], [True, True])
            self.assertEqual(reference["Postcard"][1]["pass"], [True, False])
            self.assertEqual(reference["Postcard"][1]["gain"], [10, 9.999995])
            scan = next(r for r in rows if r["task"] == "quantity")
            self.assertEqual(scan["controls"]["Postcard"][0]["pass"], [True, True])
            self.assertEqual(scan["controls"]["Streaming JSON"][0]["gain"], [1, 1])
            with self.assertRaisesRegex(ValueError, "same samples"):
                report.pairs([(a, a)])
            (b / "summary.csv").write_text("changed", encoding="ascii")
            with self.assertRaisesRegex(ValueError, "summary disagrees"):
                report.pairs([(a, b)])

    def test_report_pairs_the_fastest_format_per_process_and_percentile(self):
        from tools import report

        # Both named controls hit tenfold when assessed separately.
        # Each wins a different run at the median and a different one at p95.
        def records(scale):
            for trial in (1, 2):
                for row in self.samples():
                    row[0] = trial
                    mid, tail = {
                        "json": (90, 220) if trial == 1 else (110, 180),
                        "postcard": (110, 180) if trial == 1 else (90, 220),
                        "json_stream": (70, 160),
                    }.get(row[4], (10, 20))
                    row[-1] = scale * (tail if row[-2] == 10 else mid)
                    yield row

        with tempfile.TemporaryDirectory() as temp:
            first = self.write_study(Path(temp) / "a", list(records(1)))
            second = self.write_study(Path(temp) / "b", list(records(2)))
            groups = {p["title"]: p["rows"] for p in report.pairs([(first, second)])}

        row = next(
            r
            for r in groups["Borrow"]
            if r["task"] == "write" and r["variant"] == "general"
        )
        refs = row["controls"]
        for named in ("JSON", "Postcard"):
            self.assertTrue(all(v["pass"] == [True, True] for v in refs[named]))
        for scale, score in enumerate(refs["Fastest format"], start=1):
            self.assertEqual(score["gain"], [9, 9])
            self.assertEqual(score["pass"], [False, False])
            self.assertEqual(score["runs"], [0, 0])
            self.assertEqual(score["values"], [90 * scale, 180 * scale, None])
        scan = groups["Scan"][0]["controls"]["Fastest format"]
        self.assertTrue(all(x["gain"] == [7, 8] for x in scan))
        self.assertEqual(len(groups["Update · full replacement"]), 3)
        self.assertEqual(len(groups["Update · delta against full"]), 14)
        fallback = groups["Update · adaptive fallback"]
        self.assertEqual(
            [(r["variant"], r["task"]) for r in fallback], [("capped", "all_changed")]
        )
        self.assertEqual(sum(len(rows) for rows in groups.values()), 74)

    def test_fastest_format_uses_only_available_format_controls(self):
        from tools import report

        # A copy is not a format. A legacy archive can have JSON alone.
        key = ("borrow", "1", "write", "general")
        timings = {"json": 11_000, "general": 1_100, "copy_frame": 1}

        def scores():
            data = {(*key[:3], name): {1: ns} for name, ns in timings.items()}
            times = bench.ProcessTimes(
                dict.fromkeys(data, 111), data, data, dict.fromkeys(data, 101)
            )
            return report.comparisons(times, times, key)

        self.assertEqual(list(scores()), ["JSON"])
        timings["postcard"] = 11_001
        self.assertEqual(scores()["Fastest format"][0]["pass"], [True, True])
        # Display precision cannot distinguish these durations.
        timings.update(general=10**17, json=10**18, postcard=10**18 - 1)
        decision = scores()["Fastest format"][0]
        self.assertEqual(decision["gain"], [10.0, 10.0])
        self.assertEqual(decision["pass"], [False, False])

    def test_capped_update_groups_by_actual_message_at_the_cutoff(self):
        from tools import report

        for placement in ("first", "last", "spread"):
            for k, group in ((25, "delta against full"), (26, "adaptive fallback")):
                key = ("update", "200", f"{placement}_{k}", "capped")
                title, _ = report.describe(key, sweep=True)
                self.assertEqual(title, "Change sweep · " + group)
        for rows, group in (("1", "adaptive fallback"), ("16", "delta against full")):
            title, _ = report.describe(
                ("update", rows, "one_changed", "capped"), sweep=False
            )
            self.assertEqual(title, "Update · " + group)

    def test_offline_report_is_self_contained_and_does_not_replace_another_file(self):
        from tools import report

        panels = [{"title": "</script><em>one", "rows": []}]
        with tempfile.TemporaryDirectory() as root:
            file = Path(root) / "summary.html"
            report.write(file, panels)
            first = file.read_text(encoding="utf8")
            self.assertNotIn("<em>one", first)
            self.assertNotIn("<script src=", first)
            raw = first.split('<script type="application/json" id="results">')[1].split(
                "</script>"
            )[0]
            self.assertEqual(json.loads(raw), panels)
            with self.assertRaises(FileExistsError):
                report.write(file, [])
            self.assertEqual(first, file.read_text(encoding="utf8"))
        self.assertIn("tools/report.html", package.FILES)

    def test_repacked_rust_study_cannot_count_twice(self):
        records = list(self.samples())
        header = "trial ownership rows operation codec bytes batch iteration ns".split()
        with tempfile.TemporaryDirectory() as tmp:
            pair = repack(tmp, header, records)
            summary = bench.csv_text(self.report(records)).encode("ascii")
            for folder in pair:
                (folder / "summary.csv").write_bytes(summary)
            for other in pair:
                with self.assertRaisesRegex(ValueError, "same samples"):
                    bench.print_comparison(pair[0], other)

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
        b[0]["runs"] += 1
        with self.assertRaises(ValueError):
            bench.compare(a, b)
        b[0]["runs"] -= 1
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

    def test_exactly_one_record_uses_the_same_frames_for_direct_and_vector_reads(self):
        cases = list(bench.single_cases())
        self.assertEqual(len(set(cases)), 3 * 3 * 2 * 6)
        self.assertIn(("borrow", "1", "direct_1", "json"), cases)
        self.assertIn(("owned", "1", "vector_191", "postcard"), cases)

        def records(mismatch):
            for model, size, action, codec in cases:
                width = 500
                if mismatch and action == "direct_0" and codec == "compact":
                    width += 1
                for i in range(101):
                    yield [1, model, size, action, codec, width, 96, i, 100]

        self.assertEqual(len(self.report(records(False))), 108)
        with self.assertRaisesRegex(ValueError, "single-record"):
            self.report(records(True))

    def test_projection_controls_check_source_bytes_and_complete_grids(self):
        rows = list(self.samples())
        scans = [r for r in rows if r[1] == "scan"]
        self.assertEqual(
            {r[4] for r in scans}, {"json", "json_stream", "postcard", "columnar"}
        )
        for codec in ("postcard", "json_stream", "columnar"):
            with self.subTest(codec=codec):
                with self.assertRaisesRegex(ValueError, "missing"):
                    self.report(
                        r for r in rows if not (r[1] == "scan" and r[4] == codec)
                    )
                with self.assertRaisesRegex(ValueError, "scan"):
                    self.report(
                        [*r[:5], r[5] + 1, *r[6:]]
                        if r[1] == "scan" and r[4] == codec
                        else r
                        for r in rows
                    )
        with self.assertRaisesRegex(ValueError, "missing"):
            self.report(
                r for r in rows if r[1] != "scan" or r[4] in ("json", "columnar")
            )

    def test_previous_archives_retain_their_actual_controls(self):
        from tools import report

        for path, scope in (("primary", "scan"), ("index-primary", "index")):
            with self.subTest(scope=scope):
                folder = package.ROOT / "docs" / "measurements" / path
                _, samples = bench.verified_study(folder)
                keys = samples.sizes.keys()
                self.assertTrue(any(key[0] == scope for key in keys))
                for key in keys:
                    if key[0] == scope and key[3] not in bench.CONTROLS:
                        self.assertEqual(
                            list(report.controls(keys, key)),
                            [("JSON", (*key[:3], "json"))],
                        )
                with self.assertRaisesRegex(ValueError, "missing"):
                    list(bench.summarize(folder / "samples.csv.gz"))

    def test_index_audit_matches_wire_sizes_and_does_not_count_a_cached_vector(self):
        cases = list(bench.index_cases())
        self.assertEqual(len(cases), 125)
        self.assertEqual(sum(key[3] == "postcard" for key in cases), 30)
        self.assertIn(("index", "500", "page", "postcard"), cases)

        def records(bad=False):
            for key in cases:
                _, n, op, codec = key
                batch = (
                    96
                    if op in ("lookup", "page", "serialize_page") or n == "1"
                    else 8
                    if n == "16"
                    else 1
                )
                size = 500 if op in ("page", "serialize_page") and int(n) > 16 else 1000
                if bad and op == "serialize_page" and codec == "postcard":
                    size += 1
                for i in range(51 if n == "4096" else 101):
                    yield [1, *key, size, batch, i, 100 if codec == "json" else 10]

        rows = self.report(records())
        paired = bench.compare(rows, rows)
        self.assertEqual(paired["index", "all"], (60, 60, 60, 60))
        self.assertTrue(
            all(r["postcard_x"] == 1 for r in rows if r["codec"] == "general")
        )
        for omit in (
            lambda row: row[4] == "postcard",
            lambda row: row[2] == "500",
            lambda row: row[3] == "scan" and row[4] == "postcard",
        ):
            with self.assertRaisesRegex(ValueError, "missing"):
                self.report(r for r in records() if not omit(r))
        with self.assertRaisesRegex(ValueError, "index"):
            self.report(records(True))
        # Two matching but incorrect lengths must not pass as a valid selection.
        whole = list(records())
        for row in whole:
            if row[2] == "500" and row[4] == "postcard":
                row[5] = 1000
        with self.assertRaisesRegex(ValueError, "index"):
            self.report(whole)

        from tools import report

        with tempfile.TemporaryDirectory() as tmp:
            a = self.write_study(Path(tmp) / "a", list(records()))
            repeat = list(records())
            for trial in repeat:
                trial[-1] += 1
            b = self.write_study(Path(tmp) / "b", repeat)
            (panel,) = report.pairs([(a, b)])
            self.assertFalse(panel["quick"])
            self.assertEqual(panel["unit"], "source rows")
            for row in panel["rows"]:
                self.assertIn("Postcard", row["controls"])
                n = row["n"]
                self.assertEqual(row["samples"], 51 if n == 4096 else 101)
                if row["task"] in ("page", "serialize_page"):
                    self.assertEqual(row["selected"], min(n, 16))
                elif row["task"] == "lookup":
                    self.assertEqual(row["selected"], 1)
                else:
                    self.assertNotIn("selected", row)

    def test_transport_accounts_for_ack_and_compares_the_identical_checked_page(self):
        from tools import report

        cases = list(bench.transport_cases())
        self.assertEqual(len(cases), 240)

        def records(extra=0, mismatch=False):
            for key in cases:
                _, n, op, codec = key
                size = (
                    1
                    + int(n)
                    * {"json": 256, "postcard": 84, "general": 145, "compact": 90}[
                        codec.removesuffix("_vectored")
                    ]
                )
                ns = {"json": 1300, "postcard": 1400, "general": 100}.get(codec, 150)
                if codec == "general_vectored":
                    ns = 10
                    if mismatch and op == "send_scattered":
                        size += 1
                for i in range(51 if n == "4096" else 101):
                    yield [1, *key, size, 1, i, ns + extra]

        with self.assertRaisesRegex(ValueError, "transport"):
            self.report(records(mismatch=True))
        with self.assertRaisesRegex(ValueError, "incomplete"):
            self.report(list(records())[:-1])
        with tempfile.TemporaryDirectory() as root:
            a = self.write_study(Path(root) / "a", list(records()))
            b = self.write_study(Path(root) / "b", list(records(1)))
            left = bench.verified(a)
            paired = bench.compare(left, bench.verified(b))
            self.assertEqual(paired["transport_send", "all"][0], 48)
            (panel,) = report.pairs([(a, b)])
            item = next(
                r
                for r in panel["rows"]
                if r["n"] == 500
                and r["task"] == "send_scattered"
                and r["variant"] == "general_vectored"
            )
            self.assertEqual(item["values"][0][2], 72501)
            self.assertEqual(item["samples"], 101)
            controls = item["controls"]
            self.assertEqual(controls["Contiguous · same codec"][0]["gain"], [10, 10])
            self.assertEqual(
                controls["Contiguous · same codec"][1]["pass"], [False, False]
            )
            self.assertEqual(controls["Packet · same codec"][0]["gain"], [10, 10])
            self.assertEqual(controls["Fresh · JSON"][0]["gain"], [130, 130])
            self.assertEqual(controls["Postcard"][0]["values"][2], 42001)

    def test_batched_threshold_is_checked_before_per_call_rounding(self):
        # Dividing both numbers by 96 first would give 9.999999999999998.
        def records():
            for model, size, action, codec in bench.single_cases():
                ns = {"json": 11_000, "fixed": 1_101}.get(codec, 1_100)
                for i in range(101):
                    yield [1, model, size, action, codec, 500, 96, i, ns]

        rows = self.report(records())
        for row in rows:
            matches = row["codec"] not in ("json", "fixed")
            self.assertEqual(row["runs_ge10"], int(matches))
            self.assertEqual(row["p95_ge10"], int(matches))
            if matches:
                self.assertEqual(row["speedup"], 10)
                self.assertEqual(row["median_ns"], 11.46)
                self.assertEqual(row["p95_ns"], 11.46)
        self.assertEqual(bench.compare(rows, rows)["direct", "all"], (36, 27, 27, 27))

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
    def test_distribution_includes_consistent_project_notices(self):
        expected = {"LICENSE", "NOTICE.md"}
        self.assertTrue(expected <= candidate.FIXED)
        self.assertTrue(expected <= package.FILES)
        self.assertTrue(
            {"CODE_OF_CONDUCT.md", ".github/PULL_REQUEST_TEMPLATE.md"} <= package.FILES
        )
        originals = client_packages.license_files(package.ROOT)
        self.assertEqual(set(originals), expected)
        for folder in (
            "crates/derive",
            "bindings/python",
            "bindings/native",
            "bindings/typescript",
        ):
            self.assertTrue({f"{folder}/{n}" for n in expected} <= package.FILES)
            self.assertEqual(
                client_packages.license_files(package.ROOT / folder), originals
            )

    def test_both_crates_require_exact_license_files(self):
        notices = client_packages.license_files(package.ROOT)
        for crate in package.NAMES:
            for issue in ("missing", "changed", "valid"):
                with (
                    self.subTest(crate=crate, issue=issue),
                    tempfile.TemporaryDirectory() as tmp,
                ):
                    root = Path(tmp)
                    path = root / f"{crate}-{package.VERSION}.crate"
                    members = {"Cargo.toml": b"[package]", **notices}
                    if issue == "missing":
                        del members["NOTICE.md"]
                    elif issue == "changed":
                        members["LICENSE"] = b"changed"
                    write_test_tar(path, path.stem, members)
                    if issue == "valid":
                        out = package.unpack_crate(path, root)
                        self.assertEqual(client_packages.license_files(out), notices)
                    else:
                        with self.assertRaisesRegex(ValueError, "crate license"):
                            package.unpack_crate(path, root)

    def test_source_rejects_partial_or_multiple_gzip_members(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / f"custom-serializer-{package.VERSION}-source.zip").touch()
            for name in package.NAMES:
                path = root / f"{name}-{package.VERSION}.crate"
                path.write_bytes(example_artifact(path.name))
            package.checksums(root)
            data = path.read_bytes()
            for bad in (
                data[:-1],
                data + b"\0",
                data + gzip.compress(b""),
                data[:-8] + bytes([data[-8] ^ 1]) + data[-7:],
            ):
                with self.subTest(length=len(bad)), self.assertRaises(ValueError):
                    path.write_bytes(bad)
                    package.checksums(root)

    def test_source_zip_is_independent_of_the_host_compressor(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            (root / "source.rs").write_bytes(b"pub fn example() {}\r\n" * 50)
            path = root / "bundle.zip"
            with patch.multiple(package, ROOT=root, FILES={"source.rs"}, SOURCES=()):
                package.write_zip(path)
            with zipfile.ZipFile(path) as archive:
                [entry] = archive.infolist()
                self.assertEqual(entry.compress_type, zipfile.ZIP_STORED)
                self.assertEqual(entry.date_time, (1980, 1, 1, 0, 0, 0))
                self.assertEqual(entry.create_system, 3)
                self.assertEqual(entry.external_attr >> 16, 0o100644)
                self.assertEqual(archive.read(entry), b"pub fn example() {}\n" * 50)

    def test_all_comparisons_ship_table_and_raw_samples(self):
        included = set(package.source_list())
        for study in ("pilot-primary", "pilot-repeat", "batch-primary", "batch-repeat"):
            for name in ("summary.csv", "study.json", "samples.csv.gz"):
                self.assertIn(f"docs/measurements/{study}/{name}", included)
        self.assertIn("bindings/python/stress_vectors.py", included)
        for name in ("batch.mjs", "sampling.mjs", "ranges.mjs"):
            self.assertIn(f"pilot/{name}", included)
        self.assertIn("docs/batching.md", included)
        for name in ("report.py", "report.html", "pilot_report.py"):
            self.assertIn(f"tools/{name}", included)
        for study in (
            "primary",
            "repeat",
            "sweep-primary",
            "sweep-repeat",
            "single-primary",
            "single-repeat",
            "index-primary",
            "index-repeat",
        ):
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

    def test_crate_rejects_source_only_documents(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / f"custom-serializer-{package.VERSION}.crate"
            files = client_packages.license_files(package.ROOT)
            files["START-HERE.md"] = b"source bundle only"
            write_test_tar(path, path.stem, files)
            with self.assertRaisesRegex(ValueError, "unexpected package member"):
                package.unpack_crate(path, root)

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
                path = root / f"{name}-{package.VERSION}.crate"
                path.write_bytes(example_artifact(path.name))
            source = root / f"custom-serializer-{package.VERSION}-source.zip"
            source.write_bytes(b"example")
            expected = package.checksums(root)
            source.write_bytes(b"modified")
            self.assertNotEqual(package.checksums(root), expected)
            (root / "extra.zip").write_bytes(b"surplus")
            with self.assertRaises(ValueError):
                package.checksums(root)
