"""Acceptance checks run from an independent application with generated clients."""

import json
import os
import struct
import subprocess
import sys
import unittest

from custom_serializer import SnapshotMismatch
from producer import REPLY, REQUEST, response
from stock import codec


class Inventory(unittest.TestCase):
    def test_known_changes_and_complete_page_describe_the_same_selection(self):
        for size in (1, 16, 200):
            plain = json.loads(response(1, 0, size, 0, 17))
            self.assertEqual(plain["stream"], 741)
            self.assertEqual(len(plain["rows"]), size)
            self.assertEqual(plain["rows"][0]["sku"], "P-00001")
            for layout in (2, 3, 4, 5):
                with self.subTest(layout=layout, rows=size):
                    base = codec.open(741, response(layout, 0, size, 0, 17))
                    self.assertEqual(tuple(plain["rows"]), base.rows)
                    delta = response(layout, 2, size, 1, 18)
                    self.assertEqual(delta, response(layout, 3, size, 1, 18))
                    patched = base.refresh(delta)
                    self.assertEqual(
                        patched.rows[-1]["on_hand"], base.rows[-1]["on_hand"] + 7
                    )
                    self.assertEqual(patched.rows[:-1], base.rows[:-1])
                    complete = codec.open(741, response(layout, 1, size, 1, 18))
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
