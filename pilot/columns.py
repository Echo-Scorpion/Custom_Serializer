"""Measure ordinary dictionaries and immutable dense columns separately."""

import base64
import hashlib
import json
import random
import struct
import sys
from itertools import accumulate
from operator import itemgetter
from pathlib import Path
from time import perf_counter_ns

from custom_serializer import ColumnInput, Kind, Layout
from key import codec as lookup
from producer import generated, records


def strings(field, values, tags=None):
    chunks = [v.encode("utf-8") for v in values]
    offsets = struct.pack(
        f"<{len(chunks) + 1}I", *accumulate(map(len, chunks), initial=0)
    )
    return ColumnInput(field, Kind.TEXT, b"".join(chunks), offsets, tags)


def packed(shape, rows):
    # Staging for these specific trusted fixtures. Include the new columns,
    # UTF-8 encoding, offset generation, tags and immutable copies in rows.
    sku = strings(1, map(itemgetter("sku"), rows))
    if shape == "key":
        return (sku,)
    n = len(rows)
    word = struct.Struct(f"<{n}I")
    days = [r["counted_day"] for r in rows if r["counted_day"] is not None]
    notes = [r["note"] for r in rows if r.get("note") is not None]
    return (
        sku,
        strings(2, map(itemgetter("description"), rows)),
        strings(3, map(itemgetter("bin"), rows)),
        strings(4, map(itemgetter("family"), rows)),
        *(
            ColumnInput(i, Kind.U32, word.pack(*map(itemgetter(name), rows)))
            for i, name in enumerate(
                ("on_hand", "allocated", "incoming", "unit_cents"), 5
            )
        ),
        ColumnInput(
            9, Kind.U16, struct.pack(f"<{n}H", *map(itemgetter("lead_days"), rows))
        ),
        ColumnInput(10, Kind.U32, word.pack(*map(itemgetter("reorder_at"), rows))),
        ColumnInput(11, Kind.BOOL, bytes(map(itemgetter("active"), rows))),
        ColumnInput(
            12,
            Kind.U32,
            struct.pack(f"<{len(days)}I", *days),
            tags=bytes(1 if row["counted_day"] is None else 2 for row in rows),
        ),
        strings(
            13,
            notes,
            bytes(
                0 if "note" not in row else 1 if row["note"] is None else 2
                for row in rows
            ),
        ),
    )


def base64_buffers(batch):
    count, columns = batch
    return (
        count,
        [
            (
                c.field_id,
                c.kind,
                *(
                    None if b is None else base64.b64encode(b).decode("ascii")
                    for b in c[2:]
                ),
            )
            for c in columns
        ],
    )


def control(route, source, data):
    if route == "msgpack":
        import msgspec

        return lambda: msgspec.msgpack.encode(data), msgspec.msgpack.decode
    if route == "msgspec":
        import msgspec

        return lambda: msgspec.json.encode(data), json.loads
    if route == "orjson":
        import orjson

        emit = orjson.dumps
    else:
        assert route == "json"
        encode = json.JSONEncoder(ensure_ascii=False, separators=(",", ":")).encode

        def emit(value):
            return encode(value).encode("utf-8")

    if source == "rows":
        return lambda: emit(data), json.loads
    # JSON carries each dense buffer as a base64 string. Include conversion
    # in the writer. msgspec does this itself when handed raw bytes.
    return lambda: emit(base64_buffers(data)), json.loads


def job(shape, n, rows, columns, source, route, codec, frame):
    if route == "copy":
        assert source == "ready"
        return lambda: memoryview(frame).tobytes(), frame
    if "-" in route:
        backend, layout = route.split("-")
        selected = codec.with_backend("native" if backend == "native" else "portable")
        if layout == "packed":
            if source == "ready":
                return lambda: selected.encode_columns(n, columns), frame
            return lambda: selected.encode_columns(n, packed(shape, rows)), frame
        assert source == "rows"
        kind = Layout[layout.upper()]
        return lambda: selected.encode(rows, kind), codec.encode(rows, kind)
    write, decode = control(route, source, rows if source == "rows" else (n, columns))
    payload = write()
    actual = decode(payload)
    if source == "rows":
        assert actual == rows
    else:
        count, parts = actual

        def restore(b):
            if b is None or route == "msgpack":
                return b
            return base64.b64decode(b, validate=True)

        rebuilt = tuple(
            ColumnInput(i, k, *(restore(x) for x in buffers))
            for i, k, *buffers in parts
        )
        assert count == n and rebuilt == columns
        assert codec.decode(codec.encode_columns(count, rebuilt)) == rows
    return write, payload


def cases(plan):
    for shape, n in plan["scenarios"]:
        rows = records(n)
        if shape == "key":
            rows = [{"sku": r["sku"]} for r in rows]
        codec = (lookup if shape == "key" else generated).with_backend("portable")
        frame = codec.encode(rows, Layout.COLUMNAR)
        assert codec.decode(frame) == rows
        columns = packed(shape, rows)
        size = sum(len(b) for c in columns for b in c[2:] if b is not None)
        for source, routes in plan["routes"].items():
            for route in routes:
                action, expected = job(
                    shape, n, rows, columns, source, route, codec, frame
                )
                assert action() == expected, (shape, n, source, route)
                fingerprint = int.from_bytes(
                    hashlib.sha256(expected).digest()[:8], "big"
                )
                yield (
                    (n, shape + "." + source, route),
                    action,
                    expected,
                    fingerprint,
                    size,
                )


def main(plan, run):
    shuffle = random.Random(0xC011A ^ run).shuffle
    workloads = list(cases(plan))
    for sample in range(-plan["warmups"], plan["samples"]):
        shuffle(workloads)
        for labels, action, expected, fingerprint, size in workloads:
            start = perf_counter_ns()
            output = action()
            ns = perf_counter_ns() - start
            assert output == expected, labels
            del output
            if sample >= 0:
                print(
                    run, *labels, sample, len(expected), fingerprint, size, ns, sep=","
                )


if __name__ == "__main__":
    if not __debug__:
        raise ValueError("run with assertions enabled")
    plan = json.loads(Path("plan.json").read_bytes())
    if sys.argv[1] == "fixture":
        count = max(n for _, n in plan["scenarios"])
        Path("column-rows.json").write_bytes(json.dumps(records(count)).encode("ascii"))
    else:
        main(plan, int(sys.argv[1]))
