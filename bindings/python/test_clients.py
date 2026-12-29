"""Behavior of the public named Python client."""

import unittest

from custom_serializer import (
    Field,
    Kind,
    Layout,
    Mode,
    NamedCodec,
    Schema,
    encode,
)

SCHEMA = Schema(
    9,
    2,
    (
        Field(2, Kind.TEXT, max_len=8),
        Field(4, Kind.I64, tag=2),
        Field(8, Kind.BOOL, Mode.NULLABLE),
        Field(22, Kind.BYTES, Mode.OPTIONAL, max_len=4),
    ),
)
TEMPLATE = encode(SCHEMA, [])
NAMES = ("sku", "stock", "ready", "raw")
ROWS = [
    {"sku": "000-Ø", "stock": -(2**63), "ready": None},
    {"stock": 2**63 - 1, "sku": "二", "ready": False, "raw": None},
    {"sku": "", "stock": 0, "ready": True, "raw": b"\x00\xff"},
]


class NamedClientTests(unittest.TestCase):
    def test_packed_columns_match_rows_and_check_every_boundary(self):
        from struct import pack

        from custom_serializer import ColumnInput

        fields = (
            ColumnInput(2, Kind.TEXT, "000-Ø二".encode(), pack("<4I", 0, 6, 9, 9)),
            ColumnInput(4, Kind.I64, pack("<3q", -(1 << 63), (1 << 63) - 1, 0)),
            ColumnInput(8, Kind.BOOL, b"\x00\x01", tags=bytes([1, 2, 2])),
            ColumnInput(
                22, Kind.BYTES, b"\x00\xff", pack("<II", 0, 2), bytes([0, 1, 2])
            ),
        )
        for backend in ("portable", "auto"):
            codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
            expected = codec.encode(ROWS, Layout.COLUMNAR)
            self.assertEqual(codec.encode_columns(3, fields), expected)
            self.assertEqual(codec.decode(codec.encode_columns(3, list(fields))), ROWS)
            for bad in (True, None, -1, 3.0, 100001, 2**65, 2, 4):
                with self.assertRaises(ValueError):
                    codec.encode_columns(bad, fields)
            for bad in (
                None,
                iter(fields),
                fields[:3],
                fields + fields,
                fields[::-1],
                tuple(map(tuple, fields)),
            ):
                with self.assertRaises(ValueError):
                    codec.encode_columns(3, bad)
            for i, patch in (
                (0, dict(field_id=True)),
                (0, dict(values=bytearray(fields[0].values))),
                (0, dict(offsets=memoryview(fields[0].offsets))),
                (0, dict(offsets=None)),
                (0, dict(offsets=b"")),
                (0, dict(offsets=pack("<4I", 1, 6, 9, 9))),
                (0, dict(offsets=pack("<4I", 0, 6, 10, 9))),
                (0, dict(offsets=pack("<4I", 0, 6, 6, 6))),
                (0, dict(offsets=pack("<4I", 0, 5, 9, 9))),
                (0, dict(offsets=pack("<4I", 0, 9, 6, 9))),
                (0, dict(offsets=pack("<4I", 0, 9, 9, 9))),
                (0, dict(values=b"\xff" * 9)),
                (0, dict(tags=b"\x01\x02\x02")),
                (1, dict(kind=Kind.U64)),
                (1, dict(kind=8.0)),
                (1, dict(values=bytes(25))),
                (1, dict(offsets=b"")),
                (2, dict(tags=b"\x00\x02\x02")),
                (2, dict(tags=b"\x01\x02")),
                (2, dict(tags=bytearray([1, 2, 2]))),
                (2, dict(values=b"\x00\x02")),
                (2, dict(values=b"\x00")),
                (3, dict(tags=bytes([0, 3, 2]))),
                (3, dict(tags=None)),
                (3, dict(values=b"12345", offsets=pack("<II", 0, 5))),
            ):
                bad = list(fields)
                bad[i] = bad[i]._replace(**patch)
                with self.assertRaises(ValueError, msg=str(patch)):
                    codec.encode_columns(3, bad)
            self.assertEqual(codec.encode_columns(3, fields), expected)

    def test_packed_columns_accept_empty_and_finite_scalars(self):
        from struct import pack

        from custom_serializer import ColumnInput

        schema = Schema(
            44,
            2,
            (
                Field(1, Kind.F32),
                Field(2, Kind.F64, Mode.OPTIONAL),
                Field(3, Kind.TEXT, Mode.NULLABLE),
            ),
        )
        template = encode(schema, [])
        for backend in ("portable", "auto"):
            codec = NamedCodec(template, ("f", "d", "n"), backend=backend)
            empty = (
                ColumnInput(1, 9, b""),
                ColumnInput(2, 10, b""),
                ColumnInput(3, 12, b"", bytes(4)),
            )
            self.assertEqual(
                codec.encode_columns(0, empty), codec.encode([], Layout.COLUMNAR)
            )
            good = (
                ColumnInput(1, 9, pack("<f", -0.0), tags=b"\x02"),
                ColumnInput(2, 10, pack("<d", 1.0)),
                ColumnInput(3, 12, b"", bytes(8)),
            )
            self.assertEqual(
                codec.encode_columns(1, good),
                codec.encode([{"f": -0.0, "d": 1.0, "n": ""}], Layout.COLUMNAR),
            )
            for i, fmt in enumerate(("<f", "<d")):
                for value in (float("nan"), float("inf"), float("-inf")):
                    bad = list(good)
                    bad[i] = bad[i]._replace(values=pack(fmt, value))
                    with self.assertRaises(ValueError):
                        codec.encode_columns(1, bad)

    def test_layout_is_derived_from_the_captured_bytes(self):
        from dataclasses import replace

        for backend in ("portable", "auto"):
            codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
            for selected, other in (
                (Layout.GENERAL, Layout.COMPACT),
                (Layout.COMPACT, Layout.GENERAL),
            ):
                batch = codec.prepare(ROWS, layout=selected)
                self.assertIs(batch.layout, selected)
                self.assertEqual(batch.select([])[4], selected)
                with self.assertRaises((TypeError, ValueError)):
                    replace(batch, layout=other)
                self.assertIs(replace(batch).layout, selected)

    def test_prepare_compact_pages_snapshots_and_replacements(self):
        from custom_serializer import Checkpoint

        for backend in ("portable", "auto"):
            codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
            batch = codec.prepare(ROWS, layout=Layout.COMPACT)
            self.assertEqual(batch.layout, Layout.COMPACT)
            self.assertEqual(codec.prepare(ROWS).layout, Layout.GENERAL)
            for order in ((), [2, 0, 2], range(3), range(2, -1, -1)):
                rows = [ROWS[i] for i in order]
                self.assertEqual(
                    batch.select(order), codec.encode(rows, Layout.COMPACT)
                )
                expected = codec.snapshot(12, 91, rows, Layout.COMPACT)
                self.assertEqual(batch.snapshot(12, 91, order), expected)
                pages = batch.pages(order)
                self.assertEqual(pages.snapshot(12, 91, 0, len(order)), expected)
                self.assertEqual(list(codec.open(12, expected).rows), rows)
            patch = codec.prepare([ROWS[2]], layout=Layout.COMPACT)
            updated = batch.replaced([0], patch)
            self.assertEqual(updated.layout, Layout.COMPACT)
            self.assertEqual(
                updated.select(range(3)),
                codec.encode([ROWS[2], *ROWS[1:]], Layout.COMPACT),
            )
            self.assertEqual(batch.select(range(3)), codec.encode(ROWS, Layout.COMPACT))
            with self.assertRaises(ValueError):
                batch.changes(Checkpoint(12, 91, 3), 92, [0])
            for indices in ([], [0], range(3)):
                general = codec.prepare(ROWS[: len(indices)])
                with self.assertRaises(ValueError):
                    batch.replaced(indices, general)
            for bad in (
                Layout.FIXED,
                Layout.COLUMNAR,
                0,
                5,
                True,
                1.0,
                "compact",
                None,
            ):
                with self.assertRaises(ValueError):
                    codec.prepare(ROWS, layout=bad)
            for invalid in (
                {"sku": "é" * 5},
                {"stock": 2**63},
                {"stock": True},
                {"ready": 3},
                {"more": 1},
            ):
                with self.assertRaises(ValueError):
                    codec.prepare(
                        [ROWS[1], {**ROWS[0], **invalid}], layout=Layout.COMPACT
                    )
            self.assertEqual(
                codec.prepare([], layout=Layout.COMPACT).select([]),
                codec.encode([], Layout.COMPACT),
            )

    def test_prepared_storage_includes_frame_and_offsets_for_each_revision(self):
        for backend in ("portable", "auto"):
            codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
            for records in ([], ROWS, ROWS * 100):
                frame = codec.encode(records)
                for state in (codec.prepare(records), codec.prepare_frame(frame)):
                    capacity = state.allocated_bytes
                    self.assertIs(type(capacity), int)
                    self.assertGreaterEqual(capacity, len(frame) + 4 * len(records))
                    if codec.backend == "portable":
                        self.assertEqual(capacity, len(frame) + 4 * (len(records) + 1))
                    patch = codec.prepare(ROWS[1:2] if records else [])
                    revised = state.replaced([0] if records else [], patch)
                    self.assertEqual(state.allocated_bytes, capacity)
                    self.assertGreaterEqual(
                        revised.allocated_bytes,
                        len(revised.select(range(len(revised)))) + 4 * len(revised),
                    )
                    with self.assertRaises((AttributeError, TypeError)):
                        state.allocated_bytes = 0

    def test_integer_only_validation_requires_the_exact_payload_in_every_backend(self):
        import struct

        template = encode(Schema(121, 1, (Field(1, Kind.U64), Field(2, Kind.I16))), [])
        for backend in ("portable", "auto"):
            codec = NamedCodec(template, ["count", "amount"], backend=backend)
            self.assertEqual(codec.validate_frame(template), 0)
            rows = [
                dict(count=2**64 - 1, amount=-32768),
                dict(count=0, amount=32767),
            ] * 51
            frame = codec.encode(rows)
            self.assertEqual(codec.validate_frame(frame), len(rows))
            self.assertEqual(
                codec.prepare_frame(frame).select([5, 4, 5]),
                codec.encode([rows[5], rows[4], rows[5]]),
            )
            for source in (frame + b"!", frame[:-1]):
                edited = bytearray(source)
                struct.pack_into("<I", edited, 20, len(edited) - len(template))
                for visit in (codec.prepare_frame, codec.validate_frame):
                    with self.assertRaises(ValueError):
                        visit(bytes(edited))

    def test_explicit_compact_relay_owns_checked_offsets_and_rejects_any_other_layout(
        self,
    ):
        for backend in ("portable", "auto"):
            codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
            compact = codec.encode(ROWS, Layout.COMPACT)
            self.assertEqual(
                codec.validate_frame(compact, layout=Layout.COMPACT), len(ROWS)
            )
            batch = codec.prepare_frame(compact, layout=Layout.COMPACT)
            self.assertEqual(batch.layout, Layout.COMPACT)
            self.assertEqual(
                batch.select([2, 0, 2]),
                codec.encode([ROWS[2], ROWS[0], ROWS[2]], Layout.COMPACT),
            )
            self.assertEqual(
                batch.snapshot(23, 8, range(3)),
                codec.snapshot(23, 8, ROWS, Layout.COMPACT),
            )
            patch = codec.prepare_frame(
                codec.encode([ROWS[0]], Layout.COMPACT), layout=4
            )
            revised = batch.replaced([2], patch)
            self.assertEqual(
                revised.select(range(3)),
                codec.encode([ROWS[0], ROWS[1], ROWS[0]], Layout.COMPACT),
            )
            self.assertEqual(batch.select(range(3)), compact)
            with self.assertRaises(ValueError):
                batch.replaced([2], codec.prepare([ROWS[0]]))
            for method in (codec.validate_frame, codec.prepare_frame):
                for layout in (
                    False,
                    True,
                    1.0,
                    4.0,
                    None,
                    0,
                    Layout.FIXED,
                    Layout.COLUMNAR,
                    5,
                ):
                    with self.assertRaises(ValueError):
                        method(compact, layout=layout)
                for other in (Layout.GENERAL, Layout.FIXED, Layout.COLUMNAR):
                    with self.assertRaises(ValueError):
                        method(codec.encode(ROWS, other), layout=Layout.COMPACT)
                with self.assertRaises(ValueError):
                    method(compact)
                for invalid in (
                    bytearray(compact),
                    memoryview(compact),
                    compact + b"!",
                    codec.snapshot(1, 2, ROWS, Layout.COMPACT),
                ):
                    with self.assertRaises(ValueError):
                        method(invalid, layout=Layout.COMPACT)
                for i in range(len(compact)):
                    with self.assertRaises(ValueError):
                        method(compact[:i], layout=Layout.COMPACT)
            empty = codec.prepare_frame(codec.encode([], 4), layout=4)
            self.assertEqual(empty.pages(range(0)).frame(0, 0), codec.encode([], 4))

    def test_prepare_frame_validates_every_record_and_exact_schema(self):
        source = NamedCodec(TEMPLATE, NAMES, backend="portable")
        frame = source.encode(ROWS)
        expected = source.encode([ROWS[1], ROWS[0], ROWS[1]])
        for backend in ("portable", "auto"):
            codec = source.with_backend(backend)
            current = codec.prepare_frame(frame)
            self.assertEqual(current.select([1, 0, 1]), expected)
            self.assertEqual(current.pages(range(3)).frame(0, 3), frame)
            self.assertEqual(len(codec.prepare_frame(TEMPLATE)), 0)
            for layout in (Layout.FIXED, Layout.COLUMNAR, Layout.COMPACT):
                with self.assertRaises(ValueError):
                    codec.prepare_frame(source.encode(ROWS, layout))
                with self.assertRaises(ValueError):
                    codec.validate_frame(source.encode(ROWS, layout))
            for bad in (
                memoryview(frame),
                bytearray(frame),
                frame + b"!",
                codec.snapshot(1, 2, ROWS),
                frame[:-1],
            ):
                with self.assertRaises(ValueError):
                    codec.prepare_frame(bad)
                with self.assertRaises(ValueError):
                    codec.validate_frame(bad)
            for i in range(len(frame)):
                with self.assertRaises(ValueError):
                    codec.prepare_frame(frame[:i])
                edited = frame[:i] + bytes([frame[i] ^ 0x80]) + frame[i + 1 :]
                try:
                    accepted = source.decode(edited)
                except ValueError:
                    with self.assertRaises(ValueError):
                        codec.prepare_frame(edited)
                    with self.assertRaises(ValueError):
                        codec.validate_frame(edited)
                else:
                    self.assertEqual(codec.validate_frame(edited), len(accepted))
                    self.assertEqual(
                        codec.prepare_frame(edited).select(range(len(accepted))), edited
                    )

    def test_general_relay_checks_optional_cells_and_every_scalar_width(self):
        import struct

        values = [
            255,
            65535,
            2**32 - 1,
            2**64 - 1,
            -128,
            -32768,
            -(2**31),
            -(2**63),
            -0.0,
            0.125,
            True,
            "zero\0零",
            bytes(range(12)),
        ]
        fields = tuple(
            Field(1 + i, k, m, max_len=13 if k >= 12 else 0)
            for i, (m, k) in enumerate((m, k) for m in Mode for k in Kind)
        )
        names = tuple("col" + str(f.id) for f in fields)
        schema = Schema(19, 1, fields)
        template = encode(schema, [])
        present = dict(zip(names, values * 3, strict=True))
        partial = {
            key: present[key] if f.mode == Mode.REQUIRED else None
            for key, f in zip(names, fields, strict=True)
            if f.mode != Mode.OPTIONAL
        }
        nulls = {
            key: present[key] if f.mode == Mode.REQUIRED else None
            for key, f in zip(names, fields, strict=True)
        }
        expected = [partial, present, nulls, present]
        numeric = [
            {f.id: row[key] for key, f in zip(names, fields, strict=True) if key in row}
            for row in expected
        ]
        frame = encode(schema, numeric)
        for mode in ("portable", "auto"):
            client = NamedCodec(template, names, backend=mode)
            self.assertEqual(client.validate_frame(frame), len(expected))
            self.assertEqual(client.decode(frame), expected)
            self.assertEqual(client.encode(client.decode(frame)), frame)
            self.assertEqual(
                client.prepare_frame(frame).select([3, 0]),
                client.encode([present, partial]),
            )
            # Truncate inside a cell while matching the declared payload length.
            for missing in range(1, min(156, len(frame) - len(template))):
                bad = bytearray(frame[:-missing])
                struct.pack_into("<I", bad, 20, len(bad) - len(template))
                for read in (
                    client.decode,
                    client.prepare_frame,
                    client.validate_frame,
                ):
                    with self.assertRaises(ValueError):
                        read(bytes(bad))
            for kind, bad_value in [
                (Kind.F32, struct.pack("<f", float("nan"))),
                (Kind.F64, struct.pack("<d", -float("inf"))),
                (Kind.BOOL, b"\x02"),
                (Kind.TEXT, b"\x01\0\0\0\xff"),
                (Kind.BYTES, struct.pack("<I", 10000000)),
            ]:
                f = Schema(20, 2, (Field(1, kind, Mode.OPTIONAL),))
                page = NamedCodec(encode(f, []), ["value"], backend=mode)
                record = bytearray(page.encode([{}]))
                record[-1] = 2
                record.extend(bad_value)
                struct.pack_into("<I", record, 20, len(bad_value) + 1)
                for read in (page.decode, page.prepare_frame, page.validate_frame):
                    with self.assertRaises(ValueError):
                        read(bytes(record))

    def test_send_prepared_changes_preserves_mapping_and_checkpoint(self):
        from custom_serializer import Checkpoint, SnapshotMismatch

        end = 2**64 - 1
        base = Checkpoint(end, end - 1, 3)
        for backend in ("portable", "auto"):
            codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
            pages = codec.prepare(ROWS)
            for positions in ((), [1], (0, 2), range(3)):
                expected = codec.changes(base, end, [(i, ROWS[i]) for i in positions])
                self.assertEqual(pages.changes(base, end, positions), expected)
            patch = codec.prepare(ROWS[:2])
            expected = codec.changes(
                base, end, [(0, ROWS[1]), (1, ROWS[0]), (2, ROWS[1])]
            )
            packet = patch.changes(base, end, range(3), source_positions=(1, 0, 1))
            self.assertEqual(packet, expected)
            prior = codec.open(end, codec.snapshot(end, end - 1, ROWS))
            self.assertEqual(prior.refresh(packet).rows, (ROWS[1], ROWS[0], ROWS[1]))
            with self.assertRaises(SnapshotMismatch):
                pages.changes(base, end - 1, ())
            with self.assertRaises(SnapshotMismatch):
                patch.changes(base, end, (0,))
            for bad in ([2, 1], [2, 2], [-1], [3], [True], [1.0], range(10**60), "0"):
                with self.assertRaises(ValueError):
                    pages.changes(base, end, bad)
            for source in ([0], [2, 0], [], [0, False], range(1, 3), range(10**60)):
                with self.assertRaises(ValueError):
                    patch.changes(base, end, [0, 2], source_positions=source)
            for bad in (True, -1, 2**64):
                with self.assertRaises(ValueError):
                    pages.changes(base, bad, ())
            self.assertEqual(pages.select(range(3)), codec.encode(ROWS))

    def test_delta_checks_the_original_length_before_viewing_the_buffer(self):
        from custom_serializer import apply_delta

        class OverLimit(bytes):
            def __len__(self):
                return (64 << 20) + 1

        codec = NamedCodec(TEMPLATE, NAMES)
        page = codec.open(31, codec.snapshot(31, 7, ROWS))
        data = OverLimit(codec.changes(page.checkpoint, 8, []))
        with self.assertRaisesRegex(ValueError, "byte limit"):
            page.refresh(data)
        with self.assertRaisesRegex(ValueError, "byte limit"):
            apply_delta(SCHEMA, 31, 7, list(ROWS), data)
        self.assertEqual(page.revision, 7)

    def test_low_level_empty_delta_returns_a_fresh_list(self):
        from custom_serializer import Checkpoint, apply_delta

        codec = NamedCodec(TEMPLATE, NAMES)
        start = Checkpoint(31, 7, 1)
        packet = codec.changes(start, 8, [])
        original = [{2: "key", 4: 5, 8: True}]
        for source in (packet, bytearray(packet), memoryview(packet)):
            rev, rows = apply_delta(SCHEMA, 31, 7, original, source)
            self.assertEqual((rev, rows), (8, original))
            rows.clear()
            self.assertEqual(len(original), 1)

    def test_empty_and_complete_deltas_validate_before_reusing_rows(self):
        for backend in ("portable", "auto"):
            with self.subTest(backend=backend):
                codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
                self._check_bulk_changes(codec)

    def _check_bulk_changes(self, codec):
        stream, revision = 31, 2**53 + 1
        seed = codec.snapshot(stream, revision, ROWS, Layout.COMPACT)
        page = codec.open(stream, seed)
        empty = codec.changes(page.checkpoint, revision + 1, [])
        self.assertTrue(empty.endswith(TEMPLATE))
        # The tuple is immutable. Revision and approval still advance separately.
        next_page = page.refresh(empty)
        self.assertIs(next_page.rows, page.rows)
        self.assertEqual(next_page.revision, revision + 1)
        receiver = codec.receiver(stream)
        first = receiver.accept(seed)
        calls = []

        def approve(before, after, positions):
            calls.append((before, after, positions))
            return True

        # Every byte of the zero-row frame is fixed by the checked schema.
        start = len(empty) - len(TEMPLATE)
        for pos in range(start, len(empty)):
            broken = bytearray(empty)
            broken[pos] ^= 1
            with self.assertRaises(ValueError):
                receiver.accept_checked(bytes(broken), approve)
        for bad in (empty + b"\0", empty[:-1], empty[:start]):
            with self.assertRaises(ValueError):
                receiver.accept_checked(bad, approve)
        self.assertEqual(calls, [])
        second = receiver.accept_checked(empty, approve)
        self.assertEqual(calls, [(first, second, ())])

        rows = [dict(row, stock=i) for i, row in enumerate(ROWS)]
        full = codec.changes(second.checkpoint, revision + 2, list(enumerate(rows)))
        # The table must address every row exactly once, even on replacement.
        bad_positions = full[:start] + full[start + 4 : start + 8] + full[start + 4 :]
        for bad in (bad_positions, full[:-1], full + b"\0", full[: start + 5]):
            with self.assertRaises(ValueError):
                receiver.accept_checked(bad, approve)
        self.assertEqual(len(calls), 1)
        final = receiver.accept_checked(full, approve)
        self.assertEqual(calls[-1], (second, final, (0, 1, 2)))
        final.copy_rows(1, 2)[0].clear()
        self.assertEqual(final.copy_rows(), rows)
        self.assertEqual(second.copy_rows(), ROWS)
        self.assertEqual(first.copy_rows(), ROWS)

    def test_checked_receiver_keeps_the_last_approved_page_on_rejection(self):
        for backend in ("portable", "auto"):
            with self.subTest(backend=backend):
                self._check_key_approval(NamedCodec(TEMPLATE, NAMES, backend=backend))

    def _check_key_approval(self, codec):
        stream, revision = 2**64 - 2, 2**53 + 1
        packet = codec.snapshot(stream, revision, ROWS, Layout.COMPACT)
        reader = codec.receiver(stream)
        calls = []

        def approve(before, after, positions):
            calls.append((before, after, positions))
            if before is None:
                return after.copy_rows() == ROWS
            return all(
                before.copy_rows(i, i + 1)[0]["sku"]
                == after.copy_rows(i, i + 1)[0]["sku"]
                for i in positions
            )

        first = reader.accept_checked(packet, approve)
        self.assertEqual(calls, [(None, first, None)])
        # A different key with the same numeric total must fail.
        wrong = dict(ROWS[1], sku="other")
        bad = codec.changes(first.checkpoint, revision + 1, [(1, wrong)])
        with self.assertRaisesRegex(ValueError, "snapshot rejected"):
            reader.accept_checked(bad, approve)
        self.assertEqual(len(calls), 2)
        self.assertEqual(calls[1][2], (1,))
        self.assertIs(first, reader.accept_checked(packet, approve))
        self.assertEqual(calls[-1], (first, first, ()))
        fixed = dict(ROWS[1], stock=42)
        delta = codec.changes(
            first.checkpoint, revision + 1, [(1, fixed), (2, ROWS[2])]
        )
        second = reader.accept_checked(delta, approve)
        self.assertEqual(calls[-1], (first, second, (1, 2)))
        self.assertEqual(first.copy_rows(), ROWS)
        self.assertEqual(second.copy_rows(), [ROWS[0], fixed, ROWS[2]])
        empty = codec.changes(second.checkpoint, revision + 2, [])
        third = reader.accept_checked(empty, approve)
        self.assertEqual(calls[-1], (second, third, ()))
        self.assertEqual(third.revision, revision + 2)

    def test_checked_receiver_requires_fresh_synchronous_approval_on_every_call(self):
        for backend in ("portable", "auto"):
            with self.subTest(backend=backend):
                self._check_receiver_failures(
                    NamedCodec(TEMPLATE, NAMES, backend=backend)
                )

    def _check_receiver_failures(self, codec):
        reader = codec.receiver(22)
        packet = codec.snapshot(22, 4, ROWS)
        for invalid in (None, False, 1, "yes", object()):
            with self.assertRaises(ValueError):
                reader.accept_checked(packet, lambda *_, answer=invalid: answer)
        with self.assertRaises(ValueError):
            reader.accept_checked(packet, None)

        seen = []

        def verify(prior, candidate, positions):
            seen.append((prior, candidate.revision, positions))
            candidate.copy_rows()[0].clear()
            with self.assertRaisesRegex(ValueError, "receiver busy"):
                reader.accept(packet)
            return True

        first = reader.accept_checked(packet, verify)
        self.assertEqual(seen, [(None, 4, None)])
        self.assertEqual(first.copy_rows(), ROWS)
        # A revoked role must deny even a byte-for-byte replay.
        with self.assertRaises(ValueError):
            reader.accept_checked(packet, lambda *_: False)
        self.assertIs(first, reader.accept_checked(packet, verify))
        self.assertEqual(seen[-1], (first, 4, ()))

        delta = codec.changes(first.checkpoint, 5, [(0, ROWS[1])])
        full = codec.snapshot(22, 6, ROWS, Layout.COLUMNAR)
        for bad in (
            delta[:-1],
            delta + b"x",
            full[:-1],
            full + b"x",
            codec.snapshot(21, 6, ROWS),
            codec.snapshot(22, 6, ROWS[:1]),
        ):
            with self.assertRaises(ValueError):
                reader.accept_checked(bad, verify)
        self.assertEqual(len(seen), 2)

        def cancel(prior, candidate, positions):
            prior.copy_rows().clear()
            raise RuntimeError("stale selection")

        for valid in (packet, delta, full):
            with self.assertRaisesRegex(RuntimeError, "stale selection"):
                reader.accept_checked(valid, cancel)
            self.assertIs(first, reader.accept(packet))
            self.assertEqual(first.copy_rows(), ROWS)
        approved = reader.accept_checked(full, verify)
        self.assertEqual(seen[-1], (first, 6, None))
        self.assertIs(approved, reader.accept(full))
        with self.assertRaises(ValueError):
            reader.accept_checked(delta, verify)
        self.assertEqual(len(seen), 3)

    def test_receiver_storage_is_an_explicit_choice(self):
        codec = NamedCodec(TEMPLATE, NAMES)
        initial = codec.snapshot(19, 1, ROWS)
        for sparse in (False, True):
            self.assertEqual(
                codec.receiver(19, sparse=sparse).accept(initial).copy_rows(), ROWS
            )
        for invalid in (0, 1, None, "sparse"):
            with self.assertRaises(ValueError):
                codec.receiver(19, sparse=invalid)
        with self.assertRaises(TypeError):
            codec.receiver(19, True)

    def test_retained_revisions_are_independent_across_slices_and_failed_updates(self):
        for backend in ("portable", "auto"):
            codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
            for sparse in (False, True):
                for n in (127, 128, 129, 515):
                    with self.subTest(backend=backend, count=n, sparse=sparse):
                        self._keep_revisions(codec, n, sparse)

    def _reject_and_retry(self, receiver, prior, changed, packet, candidate, repeat):
        attempts = []

        def reject(old, new, positions):
            self.assertIs(old, prior)
            self.assertEqual(positions, changed)
            self.assertEqual(new.copy_rows(), candidate)
            attempts.append(new)
            new.copy_rows(62, 66)[0].clear()
            return False

        with self.assertRaises(ValueError):
            receiver.accept_checked(packet, reject)
        with self.assertRaises(ValueError):
            receiver.accept_checked(packet[:-1], reject)
        self.assertEqual(len(attempts), 1)
        if repeat is not None:
            self.assertIs(receiver.accept(repeat), prior)
        current = receiver.accept_checked(
            packet, lambda old, new, positions: old is prior and positions == changed
        )
        self.assertIsNot(current, attempts[0])
        return current, attempts[0]

    def _keep_revisions(self, codec, n, sparse):
        stream = 2**60 + 99
        initial = 2**53
        receiver = codec.receiver(stream, sparse=sparse)
        rows = [dict(sku=str(i), stock=i, ready=None) for i in range(n)]
        full = codec.snapshot(stream, initial, rows, Layout.COMPACT)
        prior = receiver.accept(full)
        history = [(prior, rows)]
        for step, changed in enumerate(
            (
                (0,),
                (n - 1,),
                (62, 63, 64, 65),
                (),
                (1, 63, n - 1),
                tuple(range(0, n, 2)),
                tuple(range(n)),
                (n - 2,),
                (63, 64),
            ),
            1,
        ):
            edits = [
                (
                    i,
                    dict(
                        rows[i],
                        stock=2**53 + step,
                        ready=bool(i % 2),
                        raw=None if i % 3 else bytes([step]),
                    ),
                )
                for i in changed
            ]
            candidate = rows.copy()
            for i, row in edits:
                candidate[i] = row
            packet = codec.changes(prior.checkpoint, initial + step, edits)
            current, rejected = self._reject_and_retry(
                receiver, prior, changed, packet, candidate, full if step == 1 else None
            )
            self.assertEqual(prior.copy_rows(), rows)
            for start, stop in (
                (0, 0),
                (0, 1),
                (63, 64),
                (63, 66),
                (64, n),
                (n - 1, n),
                (n, n),
            ):
                self.assertEqual(current.copy_rows(start, stop), candidate[start:stop])
            history.append((rejected, candidate))
            history.append((current, candidate))
            current.copy_rows(n - 1, n)[0].clear()
            rows, prior = candidate, current

        replacement = codec.snapshot(stream, initial + 100, history[0][1], Layout.FIXED)
        recovered = receiver.accept(replacement)
        self.assertEqual(recovered.copy_rows(), history[0][1])
        self.assertIs(receiver.accept(replacement), recovered)
        for result, expected in history:
            self.assertEqual(result.copy_rows(), expected)
            self.assertEqual(result.copy_rows(63, 66), expected[63:66])

    def test_receiver_rejects_reentry_and_can_retry_after_a_decode_error(self):
        class ReentrantCodec(NamedCodec):
            attempt = True

            def open(self, stream, data):
                if self.attempt:
                    self.attempt = False
                    reader.accept(data)
                return super().open(stream, data)

        for sparse in (False, True):
            codec = ReentrantCodec(TEMPLATE, NAMES)
            wire = codec.snapshot(22, 9, ROWS)
            reader = codec.receiver(22, sparse=sparse)
            with self.assertRaisesRegex(ValueError, "receiver busy"):
                reader.accept(wire)
            self.assertEqual(reader.accept(wire).copy_rows(), ROWS)

    def test_receiver_rejects_gaps_and_conflicts_without_losing_prior_snapshot(self):
        from custom_serializer import SnapshotMismatch

        for backend in ("portable", "auto"):
            codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
            for stream in (True, -1, 2**64):
                with self.assertRaises(ValueError):
                    codec.receiver(stream)
            reader = codec.receiver(5)
            packet = codec.snapshot(5, 7, ROWS)
            current = codec.open(5, packet)
            changed = [ROWS[2], ROWS[1], ROWS[2]]
            delta = codec.changes(current.checkpoint, 8, [(0, ROWS[2])])
            with self.assertRaises(ValueError):
                reader.accept(delta)
            first = reader.accept(packet)
            for bad in (
                bytearray(packet),
                memoryview(packet),
                packet[:-1],
                delta[:-1],
                packet + b"extra",
            ):
                with self.assertRaises(ValueError):
                    reader.accept(bad)
                self.assertIs(first, reader.accept(packet))
            for conflict in (
                codec.snapshot(5, 7, changed),
                codec.snapshot(5, 6, ROWS),
                codec.snapshot(6, 8, ROWS),
                codec.snapshot(5, 9, ROWS[:2]),
            ):
                with self.assertRaises(SnapshotMismatch):
                    reader.accept(conflict)
                self.assertIs(first, reader.accept(packet))
            second = reader.accept(delta)
            self.assertEqual(second.copy_rows(), changed)
            self.assertEqual(first.copy_rows(), ROWS)
            for stale in (delta, packet, codec.snapshot(5, 8, changed)):
                with self.assertRaises(SnapshotMismatch):
                    reader.accept(stale)
            last = codec.snapshot(5, 12, ROWS, Layout.COMPACT)
            recovered = reader.accept(last)
            self.assertEqual(recovered.copy_rows(), ROWS)
            self.assertIs(recovered, reader.accept(last))
            self.assertEqual(second.revision, 8)

    def test_receiver_reuses_only_identical_full_packets_and_copies_requested_rows(
        self,
    ):
        for backend in ("portable", "auto"):
            codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
            for layout in Layout:
                wire = codec.snapshot(5, 7, ROWS, layout)
                reader = codec.receiver(5)
                page = reader.accept(wire)
                self.assertEqual(page.checkpoint, codec.open(5, wire).checkpoint)
                self.assertEqual((page.stream, page.revision, len(page)), (5, 7, 3))
                copies = page.copy_rows()
                self.assertEqual(copies, ROWS)
                copies[0]["stock"] = 11
                copies[1]["raw"] = b""
                copies.clear()
                again = reader.accept(bytes(bytearray(wire)))
                self.assertIs(page, again)
                self.assertEqual(again.copy_rows(), ROWS)
                self.assertEqual(again.copy_rows(1), ROWS[1:])
                self.assertEqual(again.copy_rows(1, 2), ROWS[1:2])
                self.assertEqual(again.copy_rows(3, 3), [])
                for bounds in [
                    (-1, 1),
                    (1, 0),
                    (1, 4),
                    (True, 2),
                    (1, False),
                    (1.0, 3),
                ]:
                    with self.assertRaises(ValueError):
                        again.copy_rows(*bounds)

    def test_replace_updates_only_sorted_positions_without_changing_existing_pages(
        self,
    ):
        codec = NamedCodec(TEMPLATE, NAMES, backend="portable")
        batch = codec.prepare(ROWS)
        prior = batch.pages([2, 1, 0])
        for mask in range(8):
            positions = [i for i in range(3) if mask & (1 << i)]
            expected = [ROWS[2 - i] if i in positions else ROWS[i] for i in range(3)]
            patch = codec.prepare([expected[i] for i in positions])
            next_batch = batch.replaced(positions, patch)
            self.assertEqual(next_batch.select(range(3)), codec.encode(expected))
            self.assertEqual(
                next_batch.select(positions), patch.select(range(len(patch)))
            )
            self.assertEqual(prior.frame(0, 3), codec.encode(ROWS[::-1]))
        patch = codec.prepare(ROWS[:2])
        for invalid in [
            (),
            (1,),
            (0, 0),
            (2, 1),
            (-1, 1),
            (0, 3),
            (False, 1),
            (0, 1.0),
        ]:
            with self.assertRaises(ValueError):
                batch.replaced(invalid, patch)
        other = NamedCodec(encode(Schema(10, 2, SCHEMA.fields), []), NAMES).prepare(
            ROWS
        )
        with self.assertRaises(ValueError):
            batch.replaced(range(3), other)
        self.assertEqual(batch.select(range(3)), codec.encode(ROWS))

    def test_empty_and_complete_range_replacements_share_immutable_batches(self):
        for backend in ("portable", "auto"):
            codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
            source = codec.prepare(ROWS)
            original = source.pages([1, 2, 0])
            all_rows = codec.prepare(ROWS[::-1])
            self.assertIs(source.replaced([], codec.prepare([])), source)
            self.assertIs(source.replaced(range(len(source)), all_rows), all_rows)
            self.assertEqual(
                original.frame(0, 3), codec.encode([ROWS[1], ROWS[2], ROWS[0]])
            )
            for invalid in ((False, 1, 2), (0, 1.0, 2), (0, 2, 1), range(2, -1, -1)):
                with self.assertRaises(ValueError):
                    source.replaced(invalid, all_rows)
            a = codec.prepare(
                [dict(ROWS[0], sku="aa"), dict(ROWS[1], sku="bbbb"), ROWS[2]]
            )
            # Unchanged total length can hide row boundaries that moved.
            for sizes in (("ab", "cccc"), ("xxxx", "ab"), ("", "z"), ("12345678", "a")):
                revised = [dict(ROWS[0], sku=sizes[0]), dict(ROWS[1], sku=sizes[1])]
                updated = a.replaced((0, 1), codec.prepare(revised))
                self.assertEqual(
                    updated.select([1, 0, 1, 2]),
                    codec.encode([revised[1], revised[0], revised[1], ROWS[2]]),
                )

    def test_integer_projection_refuses_loss_or_coercion_and_can_be_disabled(self):
        class Wrapper(int):
            pass

        schema = Schema(41, 2, (Field(1, Kind.F64), Field(2, Kind.F32)))
        strict = NamedCodec(encode(schema, []), ("count", "weight"))
        for names in [("weight",), ("count", "count"), ("unknown",), (True,), ([],)]:
            with self.assertRaises(ValueError):
                strict.with_integer_inputs(*names)
        codec = strict.with_integer_inputs("count")
        good = {"count": -12, "weight": 2.0}
        for number in [
            2**53,
            -(2**53),
            2**100,
            True,
            None,
            "1",
            Wrapper(2),
            float("inf"),
            float("nan"),
        ]:
            bad = {**good, "count": number}
            for operation in (codec.encode, codec.prepare):
                with self.subTest(number=number), self.assertRaises(ValueError):
                    operation([good, bad])
        with self.assertRaises(ValueError):
            codec.with_integer_inputs().encode([good])
        self.assertEqual(
            codec.decode(codec.encode([good])), [{"count": -12.0, "weight": 2.0}]
        )

    def test_exact_integer_projection_is_explicit_and_scoped_to_the_declared_field(
        self,
    ):
        schema = Schema(
            517,
            1,
            (
                Field(1, Kind.F64),
                Field(2, Kind.F64, Mode.OPTIONAL),
                Field(3, Kind.F64),
            ),
        )
        strict = NamedCodec(encode(schema, []), ("quantity", "min", "weight"))
        codec = strict.with_integer_inputs("quantity", "min")
        source = [
            {"quantity": 2**53 - 1, "min": None, "weight": -0.0},
            {"min": -(2**53 - 1), "quantity": 0, "weight": 1.0},
            {"weight": -0.0, "quantity": -0.0},
        ]
        normalized = [
            {"quantity": 9007199254740991.0, "min": None, "weight": -0.0},
            {"quantity": 0.0, "min": -9007199254740991.0, "weight": 1.0},
            {"quantity": -0.0, "weight": -0.0},
        ]
        for layout in Layout:
            with self.subTest(layout=layout):
                self.assertEqual(
                    codec.encode(source, layout), strict.encode(normalized, layout)
                )
                self.assertEqual(
                    codec.snapshot(2, 3, source, layout),
                    strict.snapshot(2, 3, normalized, layout),
                )
        self.assertEqual(
            codec.prepare(source).select([1, 0]), strict.encode(normalized[1::-1])
        )
        base = strict.open(2, strict.snapshot(2, 3, normalized)).checkpoint
        self.assertEqual(
            codec.changes(base, 5, [(0, source[1])]),
            strict.changes(base, 5, [(0, normalized[1])]),
        )
        self.assertEqual(
            codec.with_backend("portable").encode(source), strict.encode(normalized)
        )
        self.assertIs(type(source[0]["quantity"]), int)
        with self.assertRaises(ValueError):
            strict.encode(source)
        with self.assertRaises(ValueError):
            codec.encode([{"quantity": 1, "weight": 1}])

    def test_prepared_pages_keep_source_values_and_exact_snapshot_bytes(self):
        codec = NamedCodec(TEMPLATE, NAMES)
        rows = [row.copy() for row in ROWS]
        batch = codec.prepare(rows)
        rows[1]["sku"] = "changed"
        rows.clear()
        self.assertEqual(len(batch), 3)
        for positions in ([], [2, 0, 1, 2, 1], (0,), range(2, -1, -1)):
            selected = [ROWS[i] for i in positions]
            with self.subTest(positions=positions):
                self.assertEqual(batch.select(positions), codec.encode(selected))
                message = batch.snapshot(27, 2**64 - 1, positions)
                self.assertEqual(message, codec.snapshot(27, 2**64 - 1, selected))
                self.assertEqual(codec.open(27, message).rows, tuple(selected))
        self.assertEqual(codec.prepare([]).select([]), TEMPLATE)

    def test_preparation_and_selection_enforce_limits_before_returning_a_page(self):
        codec = NamedCodec(TEMPLATE, NAMES)
        with self.assertRaises(ValueError):
            codec.prepare([*ROWS, {"sku": "bad"}])
        with self.assertRaises(ValueError):
            codec.prepare([ROWS[0]] * 100_001)
        batch = codec.prepare(ROWS)
        for positions in (
            [1, 3],
            [-1],
            [2**64],
            [True],
            [1.0],
            {0},
            "0",
            iter([1]),
            [0] * 100_001,
            range(2**100),
        ):
            with self.subTest(kind=type(positions)), self.assertRaises(ValueError):
                batch.select(positions)
        for stream, revision in ((0, -1), (2**64, 0), (True, 0), (1, 3.0)):
            with self.assertRaises(ValueError):
                batch.snapshot(stream, revision, [0])
        self.assertEqual(batch.select([1]), codec.encode(ROWS[1:2]))

    def test_range_orders_match_strict_pages_on_both_writers(self):
        for backend in ("portable", "auto"):
            codec = NamedCodec(TEMPLATE, NAMES, backend=backend)
            batch = codec.prepare(ROWS)
            for positions in (
                range(3),
                range(1, 3),
                range(2, 3),
                range(3, 3),
                range(1 << 80, 0),
                range(2, -1, -1),
                range(0, 3, 2),
            ):
                selected = [ROWS[i] for i in positions]
                self.assertEqual(batch.select(positions), codec.encode(selected))
                self.assertEqual(
                    batch.snapshot(17, 31, positions), codec.snapshot(17, 31, selected)
                )
                pages = batch.pages(positions)
                for start in range(len(selected) + 1):
                    for end in range(start, len(selected) + 1):
                        rows = selected[start:end]
                        self.assertEqual(pages.frame(start, end), codec.encode(rows))
                        self.assertEqual(
                            pages.snapshot(17, 31, start, end),
                            codec.snapshot(17, 31, rows),
                        )
            for positions in (range(-1, 2), range(1, 4), range(1 << 80)):
                for method in (batch.pages, batch.select):
                    with self.assertRaises(ValueError):
                        method(positions)
            revised = batch.replaced(range(1, 3), codec.prepare(ROWS[:2]))
            self.assertEqual(
                revised.select(range(3)), codec.encode(ROWS[:1] + ROWS[:2])
            )

    def test_reusable_page_order_is_frozen_and_page_boundaries_are_strict(self):
        codec = NamedCodec(TEMPLATE, NAMES)
        batch = codec.prepare(ROWS)
        positions = [1, 0, 2, 1]
        pages = batch.pages(positions)
        positions.reverse()
        del batch
        self.assertEqual(len(pages), 4)
        expected = [ROWS[i] for i in (1, 0, 2, 1)]
        for start in range(5):
            for stop in range(start, 5):
                self.assertEqual(
                    pages.frame(start, stop), codec.encode(expected[start:stop])
                )
                self.assertEqual(
                    pages.snapshot(1, 2, start, stop),
                    codec.snapshot(1, 2, expected[start:stop]),
                )
        for bounds in [(-1, 2), (3, 2), (4, 5), (1, 2.0), (False, 1)]:
            with self.assertRaises(ValueError):
                pages.frame(*bounds)
        for positions in ([0, 3], [0, True], [1, -1]):
            with self.assertRaises(ValueError):
                codec.prepare(ROWS).pages(positions)

    def test_named_rows_are_equivalent_to_checked_id_rows(self):
        codec = NamedCodec(TEMPLATE, NAMES, backend="portable")
        expected = [
            {2: "000-Ø", 4: -(2**63), 8: None},
            {2: "二", 4: 2**63 - 1, 8: False, 22: None},
            {2: "", 4: 0, 8: True, 22: b"\x00\xff"},
        ]
        for layout in Layout:
            with self.subTest(layout=layout):
                frame = codec.encode(ROWS, layout)
                self.assertEqual(frame, encode(SCHEMA, expected, layout))
                self.assertEqual(codec.decode(frame), ROWS)

    def test_binding_and_input_errors_never_guess_another_field(self):
        for first in (
            "",
            1,
            "stock",
            "__proto__",
            "constructor",
            "prototype",
            "toString",
            "valueOf",
            "hasOwnProperty",
            "__defineSetter__",
            "__lookupGetter__",
            "toLocaleString",
            "a\nb",
            "\udfff",
        ):
            with self.subTest(first=first), self.assertRaises(ValueError):
                NamedCodec(TEMPLATE, (first, *NAMES[1:]))
        with self.assertRaises(ValueError):
            NamedCodec(TEMPLATE, "abcd")
        codec = NamedCodec(TEMPLATE, NAMES)
        for bad in (
            {**ROWS[0], "typo": 1},
            {**ROWS[0], "sku": "Ø" * 5},
            {**ROWS[0], "stock": 2**63},
            {**ROWS[0], "stock": True},
            {**ROWS[0], "ready": 1},
            {"sku": "A", "stock": 0},
            {**ROWS[0], "raw": b"12345"},
            {**ROWS[0], "raw": bytearray(b"x")},
            {**ROWS[0], "raw": False},
            None,
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                codec.encode([bad])
        self.assertEqual(codec.decode(codec.encode(ROWS)), ROWS)

    def test_refresh_checks_an_exact_base_and_recovers_without_mutating_the_page(self):
        from custom_serializer import Checkpoint, SnapshotMismatch

        codec = NamedCodec(TEMPLATE, NAMES)
        stream = (1 << 64) - 1
        packet = codec.snapshot(stream, 7, ROWS, Layout.COMPACT)
        self.assertEqual(packet[:12], b"CSS1" + b"\xff" * 8)
        first = codec.open(stream, packet)
        self.assertEqual(first.checkpoint, Checkpoint(stream, 7, 3))
        change = codec.changes(first.checkpoint, 8, [(0, ROWS[2])])
        self.assertEqual(change[:4], b"CSD1")
        second = first.refresh(change)
        self.assertEqual(second.rows[0], ROWS[2])
        self.assertIs(second.rows[1], first.rows[1])
        self.assertEqual(first.rows, tuple(ROWS))
        with self.assertRaises(SnapshotMismatch):
            second.refresh(change)
        with self.assertRaises(SnapshotMismatch):
            first.refresh(codec.changes(second.checkpoint, 9, []))
        with self.assertRaises(SnapshotMismatch):
            codec.open(1, packet)
        recovered = first.refresh(codec.snapshot(stream, 9, second.rows))
        self.assertEqual(recovered.rows, second.rows)
        self.assertEqual(recovered.revision, 9)
        for end in range(len(change)):
            with self.assertRaises(ValueError):
                first.refresh(change[:end])
        self.assertEqual(first.revision, 7)

    def test_reject_bad_change_lists_and_stale_or_malformed_full_messages(self):
        codec = NamedCodec(TEMPLATE, NAMES)
        start = codec.open(65, codec.snapshot(65, 7, ROWS))

        class ImplicitInt(int):
            pass

        for invalid in (
            "",
            {},
            b"",
            None,
            [(0, ROWS[0], ROWS[1])],
            [(0,)],
            [None],
            [(ImplicitInt(0), ROWS[0])],
            [iter((0, ROWS[0]))],
        ):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                codec.changes(start.checkpoint, 8, invalid)
        for positions in ([-1], [True], [3], [0, 0], [1, 0]):
            with self.subTest(positions=positions), self.assertRaises(ValueError):
                codec.changes(start.checkpoint, 8, [(i, ROWS[0]) for i in positions])
        with self.assertRaises(ValueError):
            codec.snapshot(65, 1 << 64, ROWS)
        with self.assertRaises(ValueError):
            codec.changes(start.checkpoint, 7, [])
        for bad in (
            codec.snapshot(65, 7, ROWS),
            codec.snapshot(65, 8, ROWS[:1]),
            codec.snapshot(64, 8, ROWS),
            codec.snapshot(65, 8, ROWS)[:-1],
            codec.encode(ROWS),
        ):
            with self.assertRaises(ValueError):
                start.refresh(bad)
        moved = start.refresh(codec.changes(start.checkpoint, 9, []))
        self.assertEqual(moved.rows, start.rows)
        self.assertEqual(moved.revision, 9)


if __name__ == "__main__":
    unittest.main()
