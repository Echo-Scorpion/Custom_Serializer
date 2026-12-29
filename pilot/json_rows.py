"""Optimized comparison paths for the two synthetic forwarding schemas."""

import json
import re
from array import array
from typing import Annotated


def text(s, limit):
    return (
        type(s) is str
        and len(s) <= limit
        and (s.isascii() or len(s.encode("utf8")) <= limit)
    )


def uint(n):
    return type(n) is int and 0 <= n < 2**32


def checked(shape, decode, data):
    return validate_rows(shape, decode(data))


def validate_rows(shape, values):
    if (
        type(values) is not list
        or len(values) > 100000
        or (shape == "stock" and len(values) * 13 > 1000000)
    ):
        raise ValueError("expected rows")
    for row in values:
        if type(row) is not dict or not text(row.get("sku"), 12):
            raise ValueError("bad SKU")
        if shape == "key":
            if len(row) != 1:
                raise ValueError("key fields")
            continue
        try:
            if not (
                len(row) == 12 + ("note" in row)
                and text(row["description"], 72)
                and text(row["bin"], 12)
                and text(row["family"], 20)
                and uint(row["on_hand"])
                and uint(row["allocated"])
                and uint(row["incoming"])
                and uint(row["unit_cents"])
                and uint(row["lead_days"])
                and row["lead_days"] <= 65535
                and uint(row["reorder_at"])
                and type(row["active"]) is bool
                and (row["counted_day"] is None or uint(row["counted_day"]))
                and (row.get("note") is None or text(row["note"], 48))
            ):
                raise ValueError("bad stock fields")
        except KeyError as exc:
            raise ValueError("missing stock field") from exc
    return values


def typed_row(shape):
    """Compile one strict message schema for the fixed synthetic workload."""
    import msgspec

    unsigned = Annotated[int, msgspec.Meta(ge=0, le=4294967295)]

    class Key(msgspec.Struct, forbid_unknown_fields=True):
        sku: str

    class Stock(Key, forbid_unknown_fields=True):
        description: str
        bin: str
        family: str
        on_hand: unsigned
        allocated: unsigned
        incoming: unsigned
        unit_cents: unsigned
        lead_days: Annotated[int, msgspec.Meta(ge=0, le=65535)]
        reorder_at: unsigned
        active: bool
        counted_day: unsigned | None
        note: str | None | msgspec.UnsetType = msgspec.UNSET

    return Key if shape == "key" else Stock


def typed_converters(shape):
    """Check byte lengths left by the typed decoder and preserve omitted fields."""
    import msgspec

    def bounded(row):
        if not text(row.sku, 12) or (
            shape == "stock"
            and not (
                text(row.description, 72)
                and text(row.bin, 12)
                and text(row.family, 20)
                and (
                    row.note is None or row.note is msgspec.UNSET or text(row.note, 48)
                )
            )
        ):
            raise ValueError("text byte bound")

    def dictionary(value):
        bounded(value)
        data = msgspec.structs.asdict(value)
        if shape == "stock" and value.note is msgspec.UNSET:
            del data["note"]
        return data

    return bounded, dictionary


def typed_readers(shape):
    import msgspec

    item = typed_row(shape)
    raw = msgspec.json.Decoder(list[item]).decode
    bounded, dictionary = typed_converters(shape)

    def read(data):
        values = raw(data)
        for row in values:
            bounded(row)
        return values

    def decode(data):
        return [dictionary(value) for value in raw(data)]

    return read, decode


# The fixed corpus consists of compact, flat objects with SKU first.
# Embedded user text must escape double quotes. Check the marker count
# against a full parse. This is not a general JSON parser.
_START = re.compile(rb'\{"sku":')


class Packed:
    """Keep a contiguous comma-separated block and four-byte row starts."""

    def __init__(self, frame, count):
        self.data = memoryview(frame)[1:-1]
        starts = array("I", (m.start() - 1 for m in _START.finditer(frame)))
        if len(starts) != count or not starts or starts[0] != 0:
            raise ValueError("expected nonempty, compact SKU-first rows")
        starts.append(len(frame) - 1)
        self.starts = memoryview(starts.tobytes()).cast("I")
        self.allocated_bytes = len(frame) + self.starts.nbytes

    def span(self, left, right):
        return self.data[self.starts[left] : self.starts[right] - 1]

    def pages(self, order):
        return Pages(self, order)

    def replaced(self, indices, patch):
        if len(indices) == len(self.starts) - 1:
            return patch
        # The sparse workload replaces one known row. Copy encoded bytes
        # and update only the affected suffix of the offset table.
        (i,) = indices
        start, end = self.starts[i], self.starts[i + 1] - 1
        fresh = object.__new__(Packed)
        fresh.data = memoryview(
            b"".join((self.data[:start], patch.data, self.data[end:]))
        )
        shift = len(patch.data) - (end - start)
        ends = array("I", self.starts)
        if shift:
            for j in range(i + 1, len(ends)):
                ends[j] += shift
        fresh.starts = memoryview(ends.tobytes()).cast("I")
        fresh.allocated_bytes = len(fresh.data) + fresh.starts.nbytes
        return fresh


class Pages:
    def __init__(self, batch, order):
        self.batch = batch
        self.order = None if isinstance(order, range) else tuple(order)

    def frame(self, start, stop):
        return b"".join((b"[", self.batch.span(start, stop), b"]"))

    def snapshot(self, stream, revision, start, stop):
        head = b'{"stream":%d,"revision":%d,"rows":[' % (stream, revision)
        if self.order is None:
            body = self.batch.span(start, stop)
        else:
            span = self.batch.span
            body = b",".join([span(i, i + 1) for i in self.order[start:stop]])
        return b"".join((head, body, b"]}"))


class Json:
    def __init__(self, encode, read, decode):
        self.encode = encode
        self.read = read
        self.decode = decode

    def validate(self, data):
        return len(self.read(data))

    def prepare(self, rows):
        return Packed(self.encode(rows), len(rows))

    def capture(self, data):
        return Packed(data, self.validate(data))

    def snapshot(self, stream, revision, rows):
        return self.encode(dict(stream=stream, revision=revision, rows=rows))


def json_codec(shape, kind):
    if kind == "msgspec":
        import msgspec

        return Json(msgspec.json.encode, *typed_readers(shape))
    if kind == "orjson":
        import orjson

        write, parse = orjson.dumps, orjson.loads
    elif kind == "json":
        encode = json.JSONEncoder(ensure_ascii=False, separators=(",", ":")).encode

        def write(rows):
            return encode(rows).encode("utf8")

        def parse(data):
            return json.loads(data.decode("utf8"))
    else:
        raise ValueError("unknown encoder")

    def decode(data):
        return checked(shape, parse, data)

    return Json(write, decode, decode)
