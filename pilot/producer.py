"""Synthetic inventory producer. Its only inputs are fixed-size benchmark requests."""

import json
import os
import struct
import sys
from functools import lru_cache
from time import perf_counter_ns

from custom_serializer import Checkpoint, Layout
from stock import codec as generated

STREAM = 741
# A request is a writer, workload, page size, changed count and destination revision.
REQUEST = struct.Struct("<BBHHH")
REPLY = struct.Struct("<IQQ")
codec = generated.with_backend(os.environ.get("PILOT_BACKEND", "portable"))
PORTABLE = generated.with_backend("portable")
LAYOUTS = {
    2: Layout.GENERAL,
    3: Layout.FIXED,
    4: Layout.COMPACT,
    5: Layout.COLUMNAR,
    6: Layout.GENERAL,
}
OPEN, FULL, KNOWN, DISCOVER, FRESH = range(5)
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
    if count not in (1, 16, 200) or not 0 <= changed <= count:
        raise ValueError("unsupported fixture")
    if workload == FRESH:
        if changed:
            raise ValueError("fresh reads use the original page")
        return records(count)
    initial, target, replacements = selection(count, changed)
    if workload == OPEN and not changed:
        return initial
    if workload == FULL:
        return target
    if workload == KNOWN:
        return replacements
    if workload == DISCOVER:
        # The fixture contains only exact integers, text and booleans.
        return [(i, row) for i, row in enumerate(target) if row != initial[i]]
    raise ValueError("invalid workload")


@lru_cache(maxsize=3)
def json_writer(writer):
    if writer == 1:
        return lambda x: json.dumps(
            x, ensure_ascii=False, allow_nan=False, separators=(",", ":")
        ).encode("utf8")
    if writer == 7:
        import orjson

        return orjson.dumps
    if writer == 8:
        import msgspec

        return msgspec.json.encode
    raise ValueError("unknown writer")


def serialize(writer, workload, count, revision, values):
    patch = workload in (KNOWN, DISCOVER)
    if writer in LAYOUTS:
        client = PORTABLE if writer == 6 else codec
        if patch:
            return client.changes(
                Checkpoint(STREAM, revision - 1, count), revision, values
            )
        return client.snapshot(STREAM, revision, values, LAYOUTS[writer])
    if patch:
        payload = {
            "stream": STREAM,
            "base": revision - 1,
            "revision": revision,
            "count": count,
            "changes": values,
        }
    else:
        payload = {"stream": STREAM, "revision": revision, "rows": values}
    return json_writer(writer)(payload)


def response(writer, workload, count, changed, revision):
    return serialize(
        writer, workload, count, revision, prepare(workload, count, changed)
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
        data = serialize(writer, workload, count, revision, values)
        end = perf_counter_ns()
        output.write(REPLY.pack(len(data), ready - start, end - ready))
        output.write(data)
        output.flush()


if __name__ == "__main__":
    main()
