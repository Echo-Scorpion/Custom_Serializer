"""Generate the local demo's synthetic packets and replay each path in Rust."""

import base64
import json
import os
import struct
import subprocess
from functools import lru_cache

from pilot_protocol import Workload, Writer
from producer import response, selection, serialize


def rust_verify(packets, expected):
    data = b"".join(struct.pack("<I", len(message)) + message for message in packets)
    canonical = subprocess.check_output(
        [os.environ["PILOT_RELAY"], "verify"], input=data, timeout=20
    )
    if canonical != expected:
        raise ValueError("Rust decoded a different inventory")


@lru_cache(maxsize=1)
def capture():
    # The second update touches the final eight equally spaced positions.
    # One part received additional stock in both shipments.
    _, final, entries = selection(200, 8)
    final = list(final)
    final[-1] = dict(final[-1], on_hand=final[-1]["on_hand"] + 7)
    batch = [(i, final[i]) for i, _ in entries]

    def sequence(writer):
        return dict(
            start=response(writer, Workload.OPEN, 200, 0, 17),
            one=response(writer, Workload.KNOWN, 200, 1, 18),
            eight=serialize(writer, Workload.KNOWN, 200, 19, batch),
            recover=serialize(writer, Workload.FULL, 200, 19, final),
        )

    control = sequence(Writer.JSON)
    expected = sequence(Writer.GENERAL)
    one = response(Writer.GENERAL, Workload.FULL, 200, 1, 18)
    frames = {}
    for writer in (Writer.GENERAL, Writer.FIXED, Writer.COMPACT, Writer.COLUMNAR):
        layout = writer.name.title()
        series = sequence(writer)
        rust_verify([series["start"]], expected["start"])
        rust_verify([series["start"], series["one"]], one)
        rust_verify(
            [series["start"], series["one"], series["eight"]], expected["recover"]
        )
        rust_verify([series["start"], series["recover"]], expected["recover"])
        frames[layout] = {
            key: {
                "data": base64.b64encode(packet).decode("ascii"),
                "jsonBytes": len(control[key]),
            }
            for key, packet in series.items()
        }
    return frames


if __name__ == "__main__":
    print(json.dumps(capture(), separators=(",", ":")))
