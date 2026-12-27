"""Shared request selectors for the synthetic inventory pilot."""

import json
from enum import IntEnum
from pathlib import Path

# Each ordered selection has a distinct identity, even on the same relay.
STREAMS = {1: 739, 16: 740, 200: 741}


class Writer(IntEnum):
    PIPE = 0
    JSON = 1
    GENERAL = 2
    FIXED = 3
    COMPACT = 4
    COLUMNAR = 5
    PORTABLE = 6
    ORJSON = 7
    MSGSPEC = 8


class Workload(IntEnum):
    OPEN = 0
    FULL = 1
    KNOWN = 2
    DISCOVER = 3
    FRESH = 4


def stage(app):
    """Make the same selectors available to the isolated producer and Node."""
    (app / "pilot_protocol.py").write_bytes(Path(__file__).read_bytes())
    fields = {
        "streams": STREAMS,
        "Writer": dict(Writer.__members__),
        "Workload": dict(Workload.__members__),
    }
    module = "".join(
        f"export const {key} = Object.freeze({json.dumps(value)});\n"
        for key, value in fields.items()
    )
    (app / "protocol.mjs").write_bytes(module.encode("ascii"))
