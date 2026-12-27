"""Dependency-free CSF1 reference codec. Rows are dictionaries keyed by field ID."""

import struct
from dataclasses import dataclass
from enum import IntEnum
from itertools import pairwise
from math import isfinite


class Layout(IntEnum):
    GENERAL = 1
    FIXED = 2
    COLUMNAR = 3
    COMPACT = 4


class Mode(IntEnum):
    REQUIRED = 0
    NULLABLE = 1
    OPTIONAL = 2


class Kind(IntEnum):
    U8 = 1
    U16 = 2
    U32 = 3
    U64 = 4
    I8 = 5
    I16 = 6
    I32 = 7
    I64 = 8
    F32 = 9
    F64 = 10
    BOOL = 11
    TEXT = 12
    BYTES = 13


_HEADER = struct.Struct("<4sBBHIIII")
_DESCRIPTOR = struct.Struct("<HBBII")
_DELTA = struct.Struct("<4sQQQII")
_WORD = struct.Struct("<I")
_SCALAR = {i: struct.Struct("<" + fmt) for i, fmt in enumerate("BHIQbhiqfdB", 1)}
_LIMIT = 64 * 1024 * 1024
_VALUE = 8 * 1024 * 1024
_MISSING = object()


def _require(condition, why="invalid frame"):
    if not condition:
        raise ValueError(why)


def _integer(value, low, high):
    _require(
        isinstance(value, int) and not isinstance(value, bool) and low <= value <= high,
        "integer range",
    )


@dataclass(frozen=True, slots=True)
class Field:
    id: int
    kind: int
    mode: int = 0
    max_len: int = 0
    tag: int = 0

    def minimum(self, layout):
        if self.mode or (layout == Layout.COMPACT and self.kind not in (9, 10)):
            return 1
        return 4 if self.kind >= 12 else self.size

    @property
    def size(self):
        if self.kind <= 11:
            return _SCALAR[self.kind].size
        _require(self.max_len > 0, "unbounded fixed field")
        return 4 + self.max_len


@dataclass(frozen=True, slots=True)
class Schema:
    id: int
    version: int
    fields: tuple[Field, ...]

    def __post_init__(self):
        _integer(self.id, 1, 0xFFFFFFFF)
        _integer(self.version, 1, 0xFFFFFFFF)
        object.__setattr__(self, "fields", tuple(self.fields))
        _require(0 < len(self.fields) <= 1024, "field count")
        prev = 0
        for f in self.fields:
            _integer(f.id, prev + 1, 65535)
            _integer(f.kind, 1, 13)
            _integer(f.mode, 0, 2)
            _integer(f.tag, 0, 0xFFFFFFFF)
            _integer(f.max_len, 0, 0xFFFFFFFF if f.kind >= 12 else 0)
            prev = f.id

    @classmethod
    def from_template(cls, template: bytes):
        """Load a trusted, zero-row General frame supplied alongside the application."""
        src = _Reader(template)
        magic, layout, flags, n, schema_id, version, rows, payload = _HEADER.unpack(
            src.take(_HEADER.size)
        )
        _require(
            magic == b"CSF1" and layout == 1 and flags == rows == payload == 0,
            "schema template",
        )
        _integer(n, 1, 1024)
        descriptors = src.take(n * _DESCRIPTOR.size)
        src.end()
        return cls(
            schema_id,
            version,
            tuple(Field(*f) for f in _DESCRIPTOR.iter_unpack(descriptors)),
        )

    def descriptors(self):
        return b"".join(
            _DESCRIPTOR.pack(f.id, f.kind, f.mode, f.max_len, f.tag)
            for f in self.fields
        )

    def check(self, count, layout):
        _require(
            0 <= count <= 100_000 and count * len(self.fields) <= 1_000_000,
            "row or cell limit",
        )
        if layout == 2:
            width = sum(f.size + (f.mode != 0) for f in self.fields)
            _require(
                count * width + 24 + 12 * len(self.fields) <= _LIMIT, "fixed byte limit"
            )
            return count * width
        return None


class _Reader:
    __slots__ = ("buf", "pos")

    def __init__(self, b):
        self.buf = memoryview(b)
        self.pos = 0

    def take(self, n):
        start = self.pos
        self.pos += n
        _require(n >= 0 and self.pos <= len(self.buf), "truncated frame")
        return self.buf[start : self.pos]

    def end(self):
        _require(self.pos == len(self.buf), "trailing data")

    def word(self):
        return _WORD.unpack(self.take(4))[0]

    def var(self):
        value = 0
        for shift in range(0, 64, 7):
            b = self.take(1)[0]
            _require(shift < 63 or b <= 1, "overflow")
            value |= (b & 127) << shift
            if b < 128:
                _require(not shift or b, "overlong varint")
                return value
        raise ValueError("bad varint")

    def cell(self, f, layout):
        tag = self.take(1)[0] if f.mode else 2
        _require(tag in (1, 2) or (tag == 0 and f.mode == 2), "presence")
        body = _Reader(self.take(f.size)) if layout == 2 else self
        if tag == 2:
            value = body.value(f, layout)
        else:
            value = None if tag else _MISSING
        if layout == 2:
            _require(not any(body.buf[body.pos :]), "slot padding")
        return value

    def value(self, f, layout):
        k = f.kind
        if k >= 12:
            n = self.var() if layout == 4 else self.word()
            _require(n <= _VALUE and (not f.max_len or n <= f.max_len), "value length")
            data = bytes(self.take(n))
            return data.decode("utf-8") if k == 12 else data
        fmt = _SCALAR[k]
        if layout == 4 and k <= 8:
            n = self.var()
            _integer(n, 0, (1 << (8 * fmt.size)) - 1)
            return (n >> 1) ^ -(n & 1) if k > 4 else n
        v = fmt.unpack(self.take(fmt.size))[0]
        if k == 11:
            _require(v <= 1, "boolean")
            return bool(v)
        if k in (9, 10):
            _require(isfinite(v), "nonfinite")
        return v


def decode(schema: Schema, data: bytes) -> list[dict]:
    """Read a complete, strictly typed frame and construct independent Python values."""
    _require(len(data) <= _LIMIT, "byte limit")
    src = _Reader(data)
    magic, layout, flags, fields, sid, version, n, size = _HEADER.unpack(src.take(24))
    _require(magic == b"CSF1" and 1 <= layout <= 4 and flags == 0, "header")
    _require(
        (sid, version, fields) == (schema.id, schema.version, len(schema.fields)),
        "schema",
    )
    fixed_size = schema.check(n, layout)
    if fixed_size is not None:
        _require(size == fixed_size, "fixed payload length")
    _require(src.take(12 * fields) == schema.descriptors(), "descriptors")
    body = _Reader(src.take(size))
    src.end()
    _require(
        size >= n * sum(f.minimum(layout) for f in schema.fields), "truncated cells"
    )
    if layout == 3:
        offsets = [body.word() for _ in range(fields + 1)]
        _require(offsets[0] == 0 and offsets[-1] == size - body.pos, "column directory")
        cols = []
        for field, (lo, hi) in zip(schema.fields, pairwise(offsets), strict=True):
            minimum = n * field.minimum(layout)
            _require(hi - lo >= minimum, "short column")
            if not field.mode and field.kind <= 11:
                _require(hi - lo == minimum, "column length")
            cols.append(_Reader(body.take(hi - lo)))
        body.end()
    else:
        cols = [body] * fields
    rows = []
    for _ in range(n):
        row = {}
        for f, cursor in zip(schema.fields, cols, strict=True):
            v = cursor.cell(f, layout)
            if v is not _MISSING:
                row[f.id] = v
        rows.append(row)
    for c in cols:
        c.end()
    return rows


def _var(out, v):
    while v >= 128:
        out.append((v & 127) | 128)
        v >>= 7
    out.append(v)


def _write(out, f, v, layout):
    k = f.kind
    if k >= 12:
        _require(type(v) is (str if k == 12 else bytes), "expected str or bytes")
        _require(len(v) <= _VALUE, "value length")
        b = v.encode("utf-8") if k == 12 else v
        _require(
            len(b) <= _VALUE and (not f.max_len or len(b) <= f.max_len), "value length"
        )
        if layout == 4:
            _var(out, len(b))
        else:
            out.extend(_WORD.pack(len(b)))
        out.extend(b)
        return
    fmt = _SCALAR[k]
    if k <= 8:
        bits = 8 * fmt.size
        limit = 1 << (bits - (k > 4))
        _integer(v, -limit if k > 4 else 0, limit - 1)
        if layout == 4:
            _var(out, v if k <= 4 else (2 * v if v >= 0 else -2 * v - 1))
            return
    elif k == 11:
        _require(type(v) is bool, "boolean")
    else:
        _require(type(v) is float and isfinite(v), "finite float required")
    try:
        out.extend(fmt.pack(v))
    except (OverflowError, struct.error) as exc:
        raise ValueError("number out of range") from exc


def _cell(out, f, row, layout):
    v = row.get(f.id, _MISSING)
    tag = 0 if v is _MISSING else 1 if v is None else 2
    _require(
        tag == 2 or (tag == 1 and f.mode != 0) or (tag == 0 and f.mode == 2), "presence"
    )
    if f.mode:
        out.append(tag)
    pos = len(out)
    if tag == 2:
        _write(out, f, v, layout)
    if layout == 2:
        out.extend(bytes(f.size - (len(out) - pos)))
    _require(len(out) <= _LIMIT, "byte limit")


def encode(schema: Schema, rows, layout: Layout = Layout.GENERAL) -> bytes:
    """Encode dictionaries. Keys must be field IDs and omitted fields must allow omission."""
    _integer(layout, 1, 4)
    schema.check(len(rows), layout)
    ids = {f.id for f in schema.fields}
    for row in rows:
        _require(all(type(i) is int and i in ids for i in row), "extra field")
    fields = len(schema.fields)
    out = bytearray(
        _HEADER.pack(
            b"CSF1", layout, 0, fields, schema.id, schema.version, len(rows), 0
        )
    )
    out.extend(schema.descriptors())
    start = len(out)
    if layout == 3:
        out.extend(bytes(4 * (fields + 1)))
        base = len(out)
        for i, f in enumerate(schema.fields, 1):
            for row in rows:
                _cell(out, f, row, layout)
            _WORD.pack_into(out, start + 4 * i, len(out) - base)
    else:
        for row in rows:
            for f in schema.fields:
                _cell(out, f, row, layout)
    _WORD.pack_into(out, 20, len(out) - start)
    return bytes(out)


def apply_delta(schema: Schema, stream: int, revision: int, rows, delta: bytes):
    """Return a new revision and list, preserving the dictionaries of unchanged rows."""
    _require(len(delta) <= _LIMIT, "byte limit")
    src = _Reader(delta)
    magic, s, b, new, n, changes = _DELTA.unpack(src.take(_DELTA.size))
    _require(
        magic == b"CSD1"
        and s == stream
        and b == revision
        and new > b
        and n == len(rows),
        "snapshot",
    )
    schema.check(n, 1)
    _require(changes <= n, "delta count")
    indices = []
    for _ in range(changes):
        i = src.word()
        _require(i < n and (not indices or indices[-1] < i), "delta index")
        indices.append(i)
    frame = src.buf[src.pos :]
    _require(
        len(frame) >= 24
        and frame[4] == 1
        and _WORD.unpack_from(frame, 16)[0] == changes,
        "delta layout",
    )
    replacements = decode(schema, frame)
    result = list(rows)
    for i, row in zip(indices, replacements, strict=True):
        result[i] = row
    return new, result
