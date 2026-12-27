"""Acceptance checks run from an independent application with generated clients."""

import json
import os
import struct
import subprocess
import sys
import unittest

from custom_serializer import SnapshotMismatch
from pilot_protocol import STREAMS
from producer import REPLY, REQUEST, response
from stock import codec


class Inventory(unittest.TestCase):
    def test_chunks_reassemble_the_page_and_cannot_replace_a_different_window(self):
        from pilot_protocol import Workload, Writer, range_stream

        page = codec.open(741, response(Writer.GENERAL, Workload.OPEN, 200, 0, 17))
        for width in (1, 16, 200):
            assembled = []
            for start in range(0, 200, width):
                count = min(200 - start, width)
                identity = range_stream(start, count)
                view = json.loads(
                    response(Writer.JSON, Workload.RANGE, count, start, 17)
                )
                self.assertEqual(view["stream"], identity)
                wire = response(Writer.GENERAL, Workload.RANGE, count, start, 17)
                chunk = codec.open(identity, wire)
                self.assertEqual(chunk.rows, tuple(view["rows"]))
                self.assertEqual(chunk.revision, page.revision)
                assembled.extend(chunk.rows)
                with self.assertRaises(SnapshotMismatch):
                    codec.open(identity + 1, wire)
            self.assertEqual(tuple(assembled), page.rows)
        for position, size in ((-1, 1), (0, 0), (200, 1), (192, 9), (0, 201)):
            with (
                self.subTest(position=position, size=size),
                self.assertRaises(ValueError),
            ):
                response(Writer.GENERAL, Workload.RANGE, size, position, 17)

    def test_distinct_selections_require_their_own_authorized_stream(self):
        for size, other in ((1, 16), (16, 200), (200, 1)):
            start = json.loads(response(1, 0, size, 0, 17))
            different = response(2, 0, other, 0, 17)
            with (
                self.subTest(size=size, other=other),
                self.assertRaises(SnapshotMismatch),
            ):
                codec.open(start["stream"], different)

    def test_empty_control_moves_only_the_request_and_reply_headers(self):
        reply = subprocess.check_output(
            [os.environ["PILOT_RELAY"], "relay", sys.executable], input=bytes(8)
        )
        self.assertEqual(len(reply), 28)
        self.assertEqual(REPLY.unpack_from(reply), (0, 0, 0))

    def test_demo_records_two_distinct_changes_and_complete_recovery(self):
        from base64 import b64decode

        from capture import capture

        messages = capture()
        for layout in ("General", "Fixed", "Compact", "Columnar"):
            with self.subTest(layout=layout):

                def packet(key, source=messages[layout]):
                    item = source[key]
                    self.assertGreater(item["jsonBytes"], 0)
                    return b64decode(item["data"], validate=True)

                first = codec.open(741, packet("start"))
                next_page = first.refresh(packet("one"))
                final = next_page.refresh(packet("eight"))
                self.assertEqual(first.revision, 17)
                self.assertEqual(final.revision, 19)
                self.assertEqual(len(first.rows), 200)
                self.assertEqual(
                    next_page.rows[-1]["on_hand"], first.rows[-1]["on_hand"] + 7
                )
                self.assertEqual(
                    sum(
                        a != b for a, b in zip(next_page.rows, final.rows, strict=True)
                    ),
                    8,
                )
                self.assertEqual(final.rows, first.refresh(packet("recover")).rows)
                with self.assertRaises(SnapshotMismatch):
                    first.refresh(packet("eight"))

    def test_known_changes_and_complete_page_describe_the_same_selection(self):
        for size, stream in STREAMS.items():
            plain = json.loads(response(1, 0, size, 0, 17))
            self.assertEqual(plain["stream"], stream)
            self.assertEqual(len(plain["rows"]), size)
            self.assertEqual(plain["rows"][0]["sku"], "P-00001")
            for layout in (2, 3, 4, 5):
                with self.subTest(layout=layout, rows=size):
                    base = codec.open(stream, response(layout, 0, size, 0, 17))
                    self.assertEqual(tuple(plain["rows"]), base.rows)
                    delta = response(layout, 2, size, 1, 18)
                    self.assertEqual(delta, response(layout, 3, size, 1, 18))
                    patched = base.refresh(delta)
                    self.assertEqual(
                        patched.rows[-1]["on_hand"], base.rows[-1]["on_hand"] + 7
                    )
                    self.assertEqual(patched.rows[:-1], base.rows[:-1])
                    complete = codec.open(stream, response(layout, 1, size, 1, 18))
                    self.assertEqual(complete.rows, patched.rows)
                    with self.assertRaises(SnapshotMismatch):
                        patched.refresh(delta)
                    with self.assertRaises(SnapshotMismatch):
                        base.refresh(response(layout, 2, size, 1, 19))
                    repaired = base.refresh(response(layout, 1, size, 1, 19))
                    self.assertEqual(repaired.rows, patched.rows)
                    self.assertEqual(repaired.revision, 19)

    def test_real_relay_and_typed_rust_verifier(self):
        relay = os.environ["PILOT_RELAY"]
        asks = [
            (1, 0, 200, 0, 17),
            (2, 0, 200, 0, 17),
            (2, 2, 200, 1, 18),
            (4, 1, 200, 8, 20),
        ]
        data = subprocess.check_output(
            [relay, "relay", sys.executable],
            input=b"".join(REQUEST.pack(*ask) for ask in asks),
        )
        messages = []
        for ask in asks:
            length, prepared, encoded = REPLY.unpack_from(data)
            elapsed = struct.unpack_from("<Q", data, REPLY.size)[0]
            self.assertGreaterEqual(elapsed, prepared + encoded)
            start = REPLY.size + 8
            packet = data[start : start + length]
            self.assertEqual(packet, response(*ask))
            messages.append(packet)
            data = data[start + length :]
        self.assertEqual(data, b"")
        result = subprocess.check_output(
            [relay, "verify"],
            input=b"".join(
                struct.pack("<I", len(packet)) + packet for packet in messages[1:]
            ),
        )
        self.assertEqual(result, response(2, 1, 200, 8, 20))


if __name__ == "__main__":
    unittest.main()
