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
