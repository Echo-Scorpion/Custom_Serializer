"""Synthetic inventory producer. Its only inputs are fixed-size benchmark requests."""

import json
import os
import struct
import sys
from functools import lru_cache
from time import perf_counter_ns

from custom_serializer import Checkpoint, Layout
from pilot_protocol import STREAMS, Workload, Writer, range_stream
from stock import codec as generated

# A range uses the fourth request field for the start instead of a changed count.
REQUEST = struct.Struct("<BBHHH")
REPLY = struct.Struct("<IQQ")
codec = generated.with_backend(os.environ.get("PILOT_BACKEND", "portable"))
PORTABLE = generated.with_backend("portable")
LAYOUTS = {
    Writer.GENERAL: Layout.GENERAL,
    Writer.FIXED: Layout.FIXED,
    Writer.COMPACT: Layout.COMPACT,
    Writer.COLUMNAR: Layout.COLUMNAR,
    Writer.PORTABLE: Layout.GENERAL,
}
PARTS = (
    ("Linear bearing Ø12", "Motion"),
    ("Drive belt 6 mm", "Motion"),
    ('Panel latch 2"', "Hardware"),
    ("Shielded cable", "Electrical"),
    ("M6 hex bolt", "Hardware"),
    ("Filter cartridge", "Service"),
    ("Nylon spacer", "Hardware"),
    ("Controller board", "Electrical"),
)


def records(count):
    page = []
    for i in range(count):
        label, group = PARTS[i % len(PARTS)]
        qty = (i * 43 + 9) % 330
        row = {
            "sku": f"P-{i + 1:05}",
            "description": f"{label} · {i // 8 + 1:02}",
            "bin": f"{chr(65 + i % 6)}-{(i * 7) % 24 + 1:02}-{i % 4 + 1}",
            "family": group,
            "on_hand": qty,
            "allocated": min(qty, (i * 7 + 1) % 49),
            "incoming": (i % 5) * 16,
            "unit_cents": 75 + (i * 199) % 9850,
            "lead_days": 1 + i % 24,
            "reorder_at": 12 + (i * 17) % 50,
            "active": (i + 1) % 23 != 0,
            "counted_day": None if i % 7 == 0 else 20_400 - i % 30,
        }
        if i % 4:
            row["note"] = (
                None if i % 4 == 1 else f"Lot {i // 7 + 1:03} \\ bay {i % 5 + 1}"
            )
        page.append(row)
    return page


@lru_cache(maxsize=24)
def selection(count, changed):
    initial = records(count)
    target = list(initial)
    replacements = []
    for k in range(1, changed + 1):
        i = k * count // changed - 1
        target[i] = dict(initial[i], on_hand=initial[i]["on_hand"] + 7)
        replacements.append((i, target[i]))
    return initial, target, replacements


def prepare(workload, count, changed):
    if workload == Workload.RANGE:
        start = changed
        range_stream(start, count)
        return selection(200, 0)[0][start : start + count]
    if count not in STREAMS or not 0 <= changed <= count:
        raise ValueError("unsupported fixture")
    if workload == Workload.FRESH:
        if changed:
            raise ValueError("fresh reads use the original page")
        return records(count)
    initial, target, replacements = selection(count, changed)
    if workload == Workload.OPEN and not changed:
        return initial
    if workload == Workload.FULL:
        return target
    if workload == Workload.KNOWN:
        return replacements
    if workload == Workload.DISCOVER:
        # The fixture contains only exact integers, text and booleans.
        return [(i, row) for i, row in enumerate(target) if row != initial[i]]
    raise ValueError("invalid workload")


@lru_cache(maxsize=3)
def json_writer(writer):
    if writer == Writer.JSON:
        return lambda x: json.dumps(
            x, ensure_ascii=False, allow_nan=False, separators=(",", ":")
        ).encode("utf8")
    if writer == Writer.ORJSON:
        import orjson

        return orjson.dumps
    if writer == Writer.MSGSPEC:
        import msgspec

        return msgspec.json.encode
    raise ValueError("unknown writer")


def serialize(writer, workload, count, revision, values, argument=0):
    stream = (
        range_stream(argument, count) if workload == Workload.RANGE else STREAMS[count]
    )
    patch = workload in (Workload.KNOWN, Workload.DISCOVER)
    if writer in LAYOUTS:
        client = PORTABLE if writer == Writer.PORTABLE else codec
        if patch:
            return client.changes(
                Checkpoint(stream, revision - 1, count), revision, values
            )
        return client.snapshot(stream, revision, values, LAYOUTS[writer])
    if patch:
        payload = {
            "stream": stream,
            "base": revision - 1,
            "revision": revision,
            "count": count,
            "changes": values,
        }
    else:
        payload = {"stream": stream, "revision": revision, "rows": values}
    return json_writer(writer)(payload)


def response(writer, workload, count, changed, revision):
    return serialize(
        writer, workload, count, revision, prepare(workload, count, changed), changed
    )


def main():
    source = sys.stdin.buffer
    output = sys.stdout.buffer
    while packet := source.read(REQUEST.size):
        if packet == b"\0" * REQUEST.size:
            output.write(REPLY.pack(0, 0, 0))
            output.flush()
            continue
        writer, workload, count, changed, revision = REQUEST.unpack(packet)
        start = perf_counter_ns()
        values = prepare(workload, count, changed)
        ready = perf_counter_ns()
        data = serialize(writer, workload, count, revision, values, changed)
        end = perf_counter_ns()
        output.write(REPLY.pack(len(data), ready - start, end - ready))
        output.write(data)
        output.flush()


if __name__ == "__main__":
    main()
