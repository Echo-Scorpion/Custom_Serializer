"""Run against the installed extension in the optional client packaging check."""

import random
import unittest

from custom_serializer import Field, Kind, Layout, Mode, NamedCodec, Schema, encode

FIELDS = (
    Field(1, Kind.TEXT, max_len=16),
    Field(2, Kind.I64),
    Field(3, Kind.BYTES, Mode.OPTIONAL, 4),
    Field(4, Kind.BOOL, Mode.NULLABLE),
    Field(5, Kind.F32),
    Field(6, Kind.U64),
)
NAMES = ("label", "count", "bytes", "active", "rating", "version")
TEMPLATE = encode(Schema(311, 1, FIELDS), [])
GOOD = {
    "label": "\ufeff零💡",
    "count": -(2**63),
    "active": None,
    "rating": -0.0,
    "version": 2**64 - 1,
}


class NativeCodecTests(unittest.TestCase):
    def test_packed_columns_use_checked_native_path_and_recover(self):
        import struct
        from unittest.mock import patch

        from custom_serializer import ColumnInput

        codec = NamedCodec(TEMPLATE, NAMES, backend="native")
        expected = codec.with_backend("portable").encode([GOOD], Layout.COLUMNAR)
        label = GOOD["label"].encode()
        fields = (
            ColumnInput(1, Kind.TEXT, label, struct.pack("<II", 0, len(label))),
            ColumnInput(2, Kind.I64, struct.pack("<q", GOOD["count"])),
            ColumnInput(3, Kind.BYTES, b"", bytes(4), tags=b"\0"),
            ColumnInput(4, Kind.BOOL, b"", tags=b"\x01"),
            ColumnInput(5, Kind.F32, struct.pack("<f", -0.0)),
            ColumnInput(6, Kind.U64, struct.pack("<Q", GOOD["version"])),
        )
        with patch(
            "custom_serializer._encode_columns", side_effect=AssertionError("fallback")
        ):
            self.assertEqual(codec.encode_columns(1, fields), expected)
            for key, value in (
                ("tags", b"\x01"),
                ("values", b""),
                ("offsets", bytes(8)),
            ):
                broken = fields[0]._replace(**{key: value})
                with self.assertRaises(ValueError):
                    codec.encode_columns(1, (broken, *fields[1:]))
            self.assertEqual(codec.encode_columns(1, fields), expected)
        self.assertEqual(codec.decode(expected), [GOOD])

    def test_compact_relay_checks_bytes_and_keeps_native_storage(self):
        from unittest.mock import patch

        import _custom_serializer_native as ext

        native = NamedCodec(TEMPLATE, NAMES, backend="native")
        portable = native.with_backend("portable")
        values = [GOOD, {**GOOD, "count": 42, "bytes": b"x", "active": False}]
        compact = portable.encode(values, Layout.COMPACT)
        with patch(
            "custom_serializer._frame_body", side_effect=AssertionError("fallback")
        ):
            self.assertEqual(native.validate_frame(compact, layout=4), 2)
            retained = native.prepare_frame(compact, layout=Layout.COMPACT)
            self.assertEqual(retained.select(range(2)), compact)
            self.assertEqual(retained.layout, Layout.COMPACT)
            self.assertEqual(
                retained.select([1, 0, 1]),
                portable.encode([values[1], GOOD, values[1]], 4),
            )
            for bad in (
                compact[:-1],
                compact + b"!",
                portable.encode(values),
                compact[:16] + b"\xff" * 4 + compact[20:],
            ):
                for visit in (native.prepare_frame, native.validate_frame):
                    with self.assertRaises(ValueError):
                        visit(bad, layout=Layout.COMPACT)
        self.assertEqual(ext.BACKEND_API, 12)

    def test_native_compact_records_and_snapshots_do_not_fall_back_on_conversion_failure(
        self,
    ):
        from unittest.mock import patch

        native = NamedCodec(TEMPLATE, NAMES, backend="native")
        portable = native.with_backend("portable")
        sample = [
            GOOD,
            {**GOOD, "count": 127, "bytes": None},
            {**GOOD, "active": False, "count": 2**63 - 1, "bytes": b"\x00\xff"},
        ]
        expected = portable.encode(sample, 4)
        full = portable.snapshot(2**64 - 1, 2**62 + 7, sample, 4)
        with patch(
            "custom_serializer._encode", side_effect=AssertionError("second encoder")
        ):
            for rows in (sample, tuple(sample)):
                self.assertEqual(native.encode(rows, Layout.COMPACT), expected)
                self.assertEqual(
                    native.snapshot(2**64 - 1, 2**62 + 7, rows, Layout.COMPACT), full
                )
            for change in (
                {"count": True},
                {"version": -1},
                {"count": 2**63},
                {"active": 0},
                {"bytes": bytearray(1)},
                {"label": "\ud800"},
                {"rating": 1e200},
                {"rating": float("nan")},
                {"version": 2**64},
                {"unknown": 17},
            ):
                invalid = [GOOD, {**GOOD, **change}]
                with self.subTest(change=change):
                    with self.assertRaises(ValueError):
                        native.encode(invalid, 4)
                    with self.assertRaises(ValueError):
                        native.snapshot(1, 2, invalid, 4)
            self.assertEqual(native.encode(sample, 4), expected)
            self.assertEqual(native.snapshot(2**64 - 1, 2**62 + 7, sample, 4), full)

    def test_compact_decode_never_retries_portable_and_agrees_on_every_bit(self):
        from unittest.mock import patch

        native = NamedCodec(TEMPLATE, NAMES, backend="native")
        portable = native.with_backend("portable")
        sample = [
            GOOD,
            {**GOOD, "count": 0, "bytes": b"", "label": "Q", "active": False},
            {**GOOD, "count": 7, "version": 0, "bytes": None},
        ]
        frame = portable.encode(sample, 4)
        whole = portable.snapshot(99, 14, sample, 4)
        with patch("custom_serializer._decode", side_effect=AssertionError("fallback")):
            self.assertEqual(native.decode(frame), sample)
            snap = native.open(99, whole)
            self.assertEqual(snap.rows, tuple(sample))
            delta = native.changes(snap.checkpoint, 15, [(2, GOOD)])
            self.assertEqual(snap.refresh(delta).rows, (*sample[:2], GOOD))
            for bad in (whole[:-1], whole + b"!", whole[:28] + b"\0" * 12 + whole[40:]):
                with self.assertRaises(ValueError):
                    native.open(99, bad)
            with self.assertRaises(ValueError):
                native.decode(frame[:-1])
        for bit in range(8 * len(frame)):
            edited = bytearray(frame)
            edited[bit // 8] ^= 1 << (bit % 8)
            edited = bytes(edited)
            try:
                rows = portable.decode(edited)
            except ValueError:
                with self.assertRaises(ValueError):
                    native.decode(edited)
                for codec in (native, portable):
                    for visit in (codec.validate_frame, codec.prepare_frame):
                        with self.assertRaises(ValueError):
                            visit(edited, layout=4)
            else:
                self.assertEqual(native.decode(edited), rows)
                self.assertEqual(native.encode(rows, edited[4]), edited)
                if edited[4] == 4:
                    for codec in (native, portable):
                        self.assertEqual(
                            codec.validate_frame(edited, layout=4), len(rows)
                        )
                        self.assertEqual(
                            codec.prepare_frame(edited, layout=4).select(
                                range(len(rows))
                            ),
                            edited,
                        )
        self.assertEqual(native.decode(frame), sample)

    def test_compact_preparation_matches_portable_on_variable_integers(self):
        native = NamedCodec(TEMPLATE, NAMES, backend="native")
        portable = native.with_backend("portable")
        values = [0, 1, 63, 64, 127, 128, 16383, 16384, 2**32, 2**63 - 1]
        rows = [
            {
                **GOOD,
                "count": x if i % 2 else -x - 1,
                "version": 2**64 - 1 - x,
                "bytes": b"" if i % 2 else None,
            }
            for i, x in enumerate(values)
        ] + [GOOD]
        order = [10, 0, 1, 8, 9, 10, 0]
        batch = native.prepare(rows, layout=Layout.COMPACT)
        self.assertEqual(batch.layout, Layout.COMPACT)
        selected = [rows[i] for i in order]
        self.assertEqual(batch.select(order), portable.encode(selected, Layout.COMPACT))
        self.assertEqual(
            batch.snapshot(2**64 - 1, 0, order),
            portable.snapshot(2**64 - 1, 0, selected, Layout.COMPACT),
        )
        for wrong in (
            {"rating": float("inf")},
            {"count": 2**63},
            {"version": -1},
            {"bytes": b"12345"},
        ):
            with self.assertRaises(ValueError):
                native.prepare([GOOD, {**GOOD, **wrong}], layout=Layout.COMPACT)
        self.assertEqual(
            batch.select(range(len(rows))), portable.encode(rows, Layout.COMPACT)
        )

    def test_sparse_replacement_agrees_across_backends_and_fails_atomically(self):
        native = NamedCodec(TEMPLATE, NAMES, backend="native")
        portable = native.with_backend("portable")
        initial = [GOOD, {**GOOD, "bytes": None}, {**GOOD, "bytes": b"test"}]
        expected = [initial[2], initial[1], {**GOOD, "label": "", "bytes": b""}]
        for codec, other in ((native, portable), (portable, native)):
            batch = codec.prepare(initial)
            patch = codec.prepare(expected[::2])
            next_batch = batch.replaced((0, 2), patch)
            self.assertEqual(
                next_batch.snapshot(78, 5, range(3)), other.snapshot(78, 5, expected)
            )
            for invalid in [(0, 0), (2, 0), (0, 3), (True, 2), (0,), (0, 1, 2)]:
                with self.assertRaises(ValueError):
                    batch.replaced(invalid, patch)
            with self.assertRaises(ValueError):
                batch.replaced((0, 2), other.prepare(expected[::2]))
            self.assertEqual(batch.select((2, 0)), portable.encode(initial[2::-2]))

    def test_prepared_copies_match_both_clients_and_preserve_the_original(self):
        native = NamedCodec(TEMPLATE, NAMES, backend="native")
        portable = native.with_backend("portable")
        rows = [GOOD, {**GOOD, "bytes": None}, {**GOOD, "bytes": b"test"}]
        batch = native.prepare(rows)
        order = [2, 2, 1, 0]
        selected = [rows[i] for i in order]
        self.assertEqual(batch.select(order), portable.encode(selected))
        self.assertEqual(
            batch.snapshot(2**64 - 1, 9, order),
            portable.snapshot(2**64 - 1, 9, selected),
        )
        self.assertEqual(batch.select(range(3)), native.encode(rows))

    def test_optional_backend_preserves_all_values_and_returns_owned_bytes(self):
        portable = NamedCodec(TEMPLATE, NAMES, backend="portable")
        native = NamedCodec(TEMPLATE, NAMES, backend="native")
        self.assertEqual(native.backend, "native")
        self.assertEqual(portable.backend, "portable")
        self.assertEqual(NamedCodec(TEMPLATE, NAMES).backend, "native")
        rows = [GOOD, {**GOOD, "bytes": None}, {**GOOD, "bytes": b"\0\xff"}]
        keep = native.encode(rows)
        self.assertEqual(native.encode(tuple(rows)), keep)
        self.assertEqual(native.encode([]), TEMPLATE)
        for layout in Layout:
            self.assertEqual(native.encode(rows, layout), portable.encode(rows, layout))
        self.assertEqual(keep, portable.encode(rows))

    def test_unordered_and_sparse_records_stay_compatible_for_repeated_writes(self):
        rng = random.Random(77112)
        native = NamedCodec(TEMPLATE, NAMES, backend="native")
        portable = native.with_backend("portable")
        for trial in range(180):
            rows = []
            for i in range(1 + trial % 12):
                row = {
                    "label": rng.choice(("", "ABC", "Ø10", "\0", "💡")),
                    "count": rng.randrange(-(2**63), 2**63),
                    "active": rng.choice((True, None, False)),
                    "rating": rng.uniform(-0.25, 5),
                    "version": rng.randrange(2**64),
                }
                if i % 3:
                    row["bytes"] = None if i % 2 else rng.randbytes(i % 5)
                pairs = list(row.items())
                if trial % 3:
                    rng.shuffle(pairs)
                rows.append(dict(pairs))
            self.assertEqual(native.encode(rows), portable.encode(rows))
            self.assertEqual(
                native.snapshot(3, trial, rows), portable.snapshot(3, trial, rows)
            )
            first = native.open(3, native.snapshot(3, trial, rows))
            changed = [(0, GOOD)]
            self.assertEqual(
                native.changes(first.checkpoint, trial + 1, changed),
                portable.changes(first.checkpoint, trial + 1, changed),
            )

    def test_invalid_values_are_not_retried_and_do_not_contaminate_the_next_call(self):
        class ImplicitInt(int):
            pass

        native = NamedCodec(TEMPLATE, NAMES, backend="native")
        portable = native.with_backend("portable")
        good = portable.encode([GOOD])
        for invalid in (
            {**GOOD, "version": -1},
            {**GOOD, "version": 2**64},
            {**GOOD, "count": 2**63},
            {**GOOD, "count": ImplicitInt(2)},
            {**GOOD, "count": True},
            {**GOOD, "label": "x" * 17},
            {**GOOD, "label": "\udfff"},
            {**GOOD, "bytes": b"12345"},
            {**GOOD, "bytes": bytearray()},
            {**GOOD, "active": 0},
            {**GOOD, "rating": 1},
            {**GOOD, "rating": float("nan")},
            {**GOOD, "rating": 1e100},
            {**GOOD, "count": None},
            {**GOOD, "unknown": ""},
            {**GOOD, 1: "unexpected key"},
            {k: v for k, v in GOOD.items() if k != "active"},
        ):
            for codec in (native, portable):
                with (
                    self.subTest(keys=list(invalid), backend=codec.backend),
                    self.assertRaises(ValueError),
                ):
                    codec.encode([GOOD, invalid])
                self.assertEqual(codec.encode([GOOD]), good)
        with self.assertRaises(ValueError):
            native.encode([GOOD] * 100_001)

    def test_each_decoded_record_owns_its_keys_and_preserves_omissions(self):
        import math

        for width in (5, 6, 10, 11, 22, 64):
            fields = FIELDS[:width] + tuple(
                Field(i + 1, Kind.U32, Mode.OPTIONAL) for i in range(6, width)
            )
            names = NAMES[:width] + tuple(f"k{i}" for i in range(6, width))
            template = encode(Schema(812, 1, fields), [])
            codec = NamedCodec(template, names, backend="native")
            portable = codec.with_backend("portable")
            full = {**GOOD, "bytes": b"raw"}
            complete = {k: full[k] if k in full else i for i, k in enumerate(names)}
            only_required = {k: GOOD[k] for k in names if k in GOOD}
            explicit = {k: complete[k] if k in GOOD else None for k in names}
            rows = [complete, only_required, explicit, complete]
            for layout in (Layout.GENERAL, Layout.COMPACT):
                frame = portable.encode(rows, layout)
                read = codec.decode(frame)
                self.assertEqual(read, rows)
                for result, expected in zip(read, rows, strict=True):
                    self.assertIs(type(result), dict)
                    self.assertEqual(tuple(result), tuple(expected))
                    self.assertEqual(math.copysign(1, result["rating"]), -1)
                read[0].clear()
                read[1]["bytes"] = b"new"
                del read[2]["bytes"]
                self.assertEqual(read[-1], complete)
                with self.assertRaises(ValueError):
                    codec.decode(frame[:-1])
                self.assertEqual(codec.decode(frame), rows)
                self.assertEqual(codec.encode(codec.decode(frame), layout), frame)

    def test_reader_agrees_on_every_bit_change_and_recovery(self):
        native = NamedCodec(TEMPLATE, NAMES, backend="native")
        portable = native.with_backend("portable")
        self.assertEqual(native.backend, "native")
        sample = [GOOD, {**GOOD, "label": "", "count": 8, "bytes": b"ok"}]
        data = native.encode(sample)
        for offset in range(len(data)):
            for bit in range(8):
                bad = bytearray(data)
                bad[offset] ^= 1 << bit
                accepted = []
                for codec in (native, portable):
                    try:
                        rows = codec.decode(bytes(bad))
                    except ValueError:
                        accepted.append(False)
                    else:
                        self.assertEqual(codec.encode(rows), bytes(bad))
                        accepted.append(True)
                self.assertEqual(accepted[0], accepted[1], (offset, bit))
        page = native.open(4, native.snapshot(4, 7, sample))
        self.assertEqual(
            page.refresh(native.changes(page.checkpoint, 8, [(1, GOOD)])).rows,
            (GOOD, GOOD),
        )

    def test_native_envelopes_match_typed_limits_without_temporary_pages(self):
        import _custom_serializer_native as native
        from custom_serializer import Checkpoint

        engine = native.Codec(TEMPLATE, NAMES)
        portable = NamedCodec(TEMPLATE, NAMES, backend="portable")
        base = Checkpoint(2**64 - 1, 2**64 - 2, 7)
        dest = 2**64 - 1
        rows = [GOOD] * 7
        for source in (rows, tuple(rows)):
            self.assertEqual(
                engine.snapshot(base.stream, base.revision, source),
                portable.snapshot(base.stream, base.revision, source),
            )
        for changes in (
            [],
            [(0, GOOD)],
            ((0, GOOD), (6, GOOD)),
            [[0, GOOD], [4, GOOD]],
        ):
            self.assertEqual(
                engine.changes(base.stream, base.revision, base.count, dest, changes),
                portable.changes(base, dest, changes),
            )
        codec = portable.with_backend("native")
        for changes in (
            [iter((0, GOOD))],
            [None],
            "",
            [(True, GOOD)],
            [(-1, GOOD)],
            [(0, GOOD), (0, GOOD)],
            [(7, GOOD)],
            [(3, GOOD), (2, GOOD)],
            [(1, GOOD, GOOD)],
            [(0, {"label": 42})],
        ):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                codec.changes(base, dest, changes)
            self.assertEqual(
                codec.changes(base, dest, []), portable.changes(base, dest, [])
            )
        for bad_id in (-1, True, 2**64):
            with self.assertRaises(ValueError):
                codec.snapshot(bad_id, 0, [])
            with self.assertRaises(ValueError):
                codec.snapshot(0, bad_id, [])
        with self.assertRaises(ValueError):
            codec.snapshot(1, 2, [], True)


if __name__ == "__main__":
    unittest.main()
