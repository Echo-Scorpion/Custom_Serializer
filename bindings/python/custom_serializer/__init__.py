"""CSF1 codecs and snapshot updates for named records or numeric field IDs."""

import re
import struct
from array import array
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from enum import IntEnum
from itertools import chain, pairwise
from math import isfinite
from threading import Lock
from typing import Generic, NamedTuple, TypeVar, cast


class ColumnInput(NamedTuple):
    """Dense little-endian values for one field in a Columnar frame.

    Text and bytes require u32 offsets from zero through the exact end.
    Without tags all rows are present. Each supplied tag is one byte,
    0 for missing, 1 for null or 2 for the next present value.
    """

    field_id: int
    kind: int
    values: bytes
    offsets: bytes | None = None
    tags: bytes | None = None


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
_SNAPSHOT = struct.Struct("<4sQQ")
_U64 = (1 << 64) - 1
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

    def cell(self, f, layout, materialize=True):
        tag = self.take(1)[0] if f.mode else 2
        _require(tag in (1, 2) or (tag == 0 and f.mode == 2), "presence")
        body = _Reader(self.take(f.size)) if layout == 2 else self
        if tag == 2:
            value = body.value(f, layout, materialize)
        else:
            value = None if tag else _MISSING
        if layout == 2:
            _require(not any(body.buf[body.pos :]), "slot padding")
        return value

    def value(self, f, layout, materialize):
        k = f.kind
        if k >= 12:
            n = self.var() if layout == 4 else self.word()
            _require(n <= _VALUE and (not f.max_len or n <= f.max_len), "value length")
            data = self.take(n)
            if k == 12:
                return str(data, "utf-8")
            return bytes(data) if materialize else None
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
    return _decode(schema, data, tuple(f.id for f in schema.fields))


def _row_layout(layout):
    if layout is Layout.GENERAL or layout is Layout.COMPACT:
        return layout
    _require(
        type(layout) is int and layout in (Layout.GENERAL, Layout.COMPACT),
        "preparation requires General or Compact",
    )
    return Layout(layout)


def _frame_body(schema, data, plan=None):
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
    descriptors = plan.descriptors if plan else schema.descriptors()
    _require(src.take(12 * fields) == descriptors, "descriptors")
    body = _Reader(src.take(size))
    src.end()
    minimum = (
        plan.minimum
        if plan and layout == 1
        else sum(f.minimum(layout) for f in schema.fields)
    )
    _require(size >= n * minimum, "truncated cells")
    return layout, n, body


@dataclass(frozen=True, slots=True)
class _GeneralPlan:
    descriptors: bytes
    minimum: int
    fields: tuple
    integers: bool


def _general_fields(schema, keys):
    # The fourth entry is the width for a scalar or the allowed byte length
    # for a variable field. The plan holds only immutable Python values.
    return tuple(
        (
            key,
            f.mode,
            f.kind,
            _SCALAR[f.kind].size if f.kind < 12 else min(f.max_len or _VALUE, _VALUE),
        )
        for key, f in zip(keys, schema.fields, strict=True)
    )


def _general_rows(body, n, fields, *, emit=True, offsets=None):
    """Check the whole payload. Optionally keep rows or row boundaries."""
    data = body.buf
    end = len(data)
    pos = 0
    start = offsets[0] if offsets is not None else 0
    rows = []
    word = _WORD.unpack_from
    try:
        for _ in range(n):
            row = {} if emit else None
            for key, mode, kind, size in fields:
                if mode:
                    tag = data[pos]
                    pos += 1
                    if tag != 2:
                        if tag == 1:
                            if emit:
                                row[key] = None
                        elif tag != 0 or mode != 2:
                            raise ValueError("presence")
                        continue
                if kind >= 12:
                    length = word(data, pos)[0]
                    pos += 4
                    if length > size:
                        raise ValueError("value length")
                    stop = pos + length
                    if stop > end:
                        raise ValueError("truncated frame")
                    if kind == 12:
                        # A skipped row must still contain well-formed UTF-8.
                        value = str(data[pos:stop], "utf-8")
                    elif emit:
                        value = bytes(data[pos:stop])
                    pos = stop
                else:
                    if not emit and kind <= 8:
                        # Every integer bit pattern is valid. The next read
                        # or the row-end check below still enforces the bound.
                        pos += size
                        continue
                    value = _SCALAR[kind].unpack_from(data, pos)[0]
                    pos += size
                    if kind == 11:
                        if value > 1:
                            raise ValueError("boolean")
                        value = bool(value)
                    elif kind >= 9 and not isfinite(value):
                        raise ValueError("nonfinite")
                if emit:
                    row[key] = value
            if emit:
                rows.append(row)
            else:
                if pos > end:
                    raise ValueError("truncated frame")
                if offsets is not None:
                    offsets.append(start + pos)
    except (IndexError, struct.error) as error:
        raise ValueError("truncated frame") from error
    if pos != end:
        raise ValueError("trailing data")
    return rows


def _decode(schema, data, keys, plan=None):
    layout, n, body = _frame_body(schema, data, plan)
    if layout == 1:
        direct = plan.fields if plan else _general_fields(schema, keys)
        return _general_rows(body, n, direct)
    fields = len(schema.fields)
    if layout == 3:
        size = len(body.buf)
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
    cursors = tuple(zip(schema.fields, cols, keys, strict=True))
    for _ in range(n):
        row = {}
        for f, cursor, key in cursors:
            v = cursor.cell(f, layout)
            if v is not _MISSING:
                row[key] = v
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


def _cell(out, f, v, layout, accept_int):
    tag = 0 if v is _MISSING else 1 if v is None else 2
    _require(
        tag == 2 or (tag == 1 and f.mode != 0) or (tag == 0 and f.mode == 2), "presence"
    )
    if f.mode:
        out.append(tag)
    pos = len(out)
    if tag == 2:
        if accept_int and type(v) is int:
            _integer(v, -(2**53 - 1), 2**53 - 1)
            v = float(v)
        _write(out, f, v, layout)
    if layout == 2:
        out.extend(bytes(f.size - (len(out) - pos)))
    _require(len(out) <= _LIMIT, "byte limit")


def encode(schema: Schema, rows, layout: Layout = Layout.GENERAL) -> bytes:
    """Encode dictionaries. Keys must be field IDs and omitted fields must allow omission."""
    keys = tuple(f.id for f in schema.fields)
    return _encode(schema, rows, layout, keys, int)


def _column_size(field, count, column):
    _, _, values, offsets, tags = column
    _require(type(values) is bytes, "expected immutable values")
    present = count
    if tags is not None:
        _require(type(tags) is bytes and len(tags) == count, "column tags")
        present = tags.count(2)
        valid = present
        if field.mode:
            valid += tags.count(1)
        if field.mode == Mode.OPTIONAL:
            valid += tags.count(0)
        _require(valid == count, "presence")
    size = len(values) + (count if field.mode else 0)
    if field.kind < Kind.TEXT:
        _require(
            offsets is None and len(values) == field.size * present,
            "scalar column length",
        )
        if field.kind == Kind.BOOL:
            _require(max(values, default=0) <= 1, "boolean")
        elif field.kind in (Kind.F32, Kind.F64):
            _require(
                all(isfinite(v) for (v,) in _SCALAR[field.kind].iter_unpack(values)),
                "non-finite number",
            )
        return size
    _require(
        type(offsets) is bytes
        and len(offsets) == 4 * (present + 1)
        and offsets[:4] == bytes(4),
        "column offsets",
    )
    return size + 4 * present


def _append_column(out, field, count, column):
    _, _, values, offsets, tags = column
    if offsets is None and not field.mode:
        out.extend(values)
        return
    start = 0
    cursor = 4
    data = memoryview(values)
    width = field.size if offsets is None else None
    for i in range(count):
        if field.mode:
            tag = 2 if tags is None else tags[i]
            out.append(tag)
            if tag != 2:
                continue
        if offsets is None:
            end = start + width
        else:
            (end,) = _WORD.unpack_from(offsets, cursor)
            cursor += 4
            _require(start <= end <= len(data), "column offset")
            length = end - start
            _require(
                length <= _VALUE and (not field.max_len or length <= field.max_len),
                "value length",
            )
            if field.kind == Kind.TEXT:
                # Check each boundary. Two adjacent partial sequences can
                # form a well-formed string when decoded together.
                values[start:end].decode("utf-8")
            out.extend(_WORD.pack(length))
        out.extend(data[start:end])
        start = end
    _require(start == len(data), "column end")


def _encode_columns(template, fields, count, columns):
    start = len(template)
    base = start + 4 * (len(fields) + 1)
    length = base
    for field, column in zip(fields, columns, strict=True):
        length += _column_size(field, count, column)
        _require(length <= _LIMIT, "byte limit")
    out = bytearray(template)
    out[4] = Layout.COLUMNAR
    _WORD.pack_into(out, 16, count)
    _WORD.pack_into(out, 20, length - start)
    out.extend(bytes(base - start))
    for i, (field, column) in enumerate(zip(fields, columns, strict=True), 1):
        _append_column(out, field, count, column)
        _WORD.pack_into(out, start + 4 * i, len(out) - base)
    return bytes(out)


def _bounded_input(schema, values, layout):
    schema.check(len(values), layout)
    if type(values) is list:
        # Another thread may change the list between the preflight check and
        # capture. Bound the copy, then use only the frozen length and items.
        maximum = min(100_000, 1_000_000 // len(schema.fields))
        values = tuple(values[: maximum + 1])
        schema.check(len(values), layout)
    return values


def _encode(schema, rows, layout, keys, key_type, *, offsets=None, integer_inputs=()):
    _integer(layout, 1, 4)
    rows = _bounded_input(schema, rows, layout)
    ids = set(keys)
    for row in rows:
        if key_type is str:
            _require(type(row) is dict, "expected dictionary")
            _require(
                all(
                    v is None or type(v) in (int, float, str, bytes, bool)
                    for v in row.values()
                ),
                "expected a built-in scalar",
            )
        _require(all(type(i) is key_type and i in ids for i in row), "extra field")
    fields = len(schema.fields)
    plan = tuple(
        (f, key, key in integer_inputs)
        for f, key in zip(schema.fields, keys, strict=True)
    )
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
        for i, (f, key, accept_int) in enumerate(plan, 1):
            for row in rows:
                _cell(out, f, row.get(key, _MISSING), layout, accept_int)
            _WORD.pack_into(out, start + 4 * i, len(out) - base)
    else:
        if offsets is not None:
            offsets.append(start)
        for row in rows:
            for f, key, accept_int in plan:
                _cell(out, f, row.get(key, _MISSING), layout, accept_int)
            if offsets is not None:
                offsets.append(len(out))
    _WORD.pack_into(out, 20, len(out) - start)
    return bytes(out)


def apply_delta(schema: Schema, stream: int, revision: int, rows, delta: bytes):
    """Return a new revision and list, preserving the dictionaries of unchanged rows."""
    new, updated, _ = _apply_delta(
        schema, stream, revision, rows, delta, tuple(f.id for f in schema.fields)
    )
    return new, updated


class SnapshotMismatch(ValueError):
    """This update cannot advance the caller's current snapshot."""


def _apply_delta(schema, stream, revision, rows, delta, keys, codec=None):
    _require(len(delta) <= _LIMIT, "byte limit")
    if type(delta) is not bytes:
        # A subclass can report a different size. Bound the actual buffer
        # as well and keep the view alive while reading byte offsets.
        delta = memoryview(delta)
        _require(delta.nbytes <= _LIMIT, "byte limit")
        _require(
            delta.ndim == 1 and delta.itemsize == 1 and delta.c_contiguous,
            "expected byte buffer",
        )
    _require(len(delta) >= _DELTA.size, "truncated frame")
    magic, s, b, new, n, changes = _DELTA.unpack_from(delta)
    _require(magic == b"CSD1", "delta signature")
    if s != stream or b != revision or new <= b or n != len(rows):
        raise SnapshotMismatch("incompatible delta")
    schema.check(n, 1)
    _require(changes <= n, "delta count")
    if changes == 0 and codec is not None and type(delta) is bytes:
        # A General frame for zero rows must equal this exact schema
        # template, including the descriptor table and zero payload size.
        _require(
            len(delta) == _DELTA.size + len(codec._template)
            and delta.startswith(codec._template, _DELTA.size),
            "empty frame",
        )
        return new, rows, []
    at = _DELTA.size + _WORD.size * changes
    _require(at + _HEADER.size <= len(delta), "truncated frame")
    indices = []
    if changes == 1:
        i = _WORD.unpack_from(delta, _DELTA.size)[0]
        _require(i < n, "delta index")
        indices.append(i)
    elif changes:
        for (i,) in _WORD.iter_unpack(memoryview(delta)[_DELTA.size : at]):
            _require(i < n and (not indices or indices[-1] < i), "delta index")
            indices.append(i)
    _require(
        delta[at + 4] == Layout.GENERAL
        and _WORD.unpack_from(delta, at + 16)[0] == changes,
        "delta layout",
    )
    replacements = (
        codec._read(delta, at)
        if codec is not None
        else _decode(schema, memoryview(delta)[at:], keys)
    )
    # A full, strictly increasing set of positions covers the page in
    # order. The low-level API still owes its caller a fresh mutable list.
    if codec is not None and (changes == n or changes == 0):
        _require(len(replacements) == changes, "delta count")
        return new, rows if not changes else replacements, indices
    if codec is not None and type(rows) is _RowBlocks and 0 < changes * 8 < n:
        # Dense replacements are cheaper to fold into a flat list in one pass.
        _require(len(replacements) == changes, "delta count")
        return new, rows.replace(indices, replacements), indices
    result = list(rows)
    for i, row in zip(indices, replacements, strict=True):
        result[i] = row
    return new, result, indices


_Row = TypeVar("_Row")
# Keep portable names consistent with JavaScript's ordinary row objects.
_RESERVED_NAMES = frozenset(
    {
        "",
        "__proto__",
        "prototype",
        "constructor",
        "toString",
        "toLocaleString",
        "valueOf",
        "hasOwnProperty",
        "isPrototypeOf",
        "propertyIsEnumerable",
        "__defineGetter__",
        "__defineSetter__",
        "__lookupGetter__",
        "__lookupSetter__",
    }
)


@dataclass(frozen=True, slots=True)
class Checkpoint:
    """Identity of an ordered selection with no record storage."""

    stream: int
    revision: int
    count: int

    def __post_init__(self):
        _integer(self.stream, 0, _U64)
        _integer(self.revision, 0, _U64)
        _integer(self.count, 0, 100_000)


@dataclass(frozen=True, slots=True)
class Snapshot(Generic[_Row]):
    """Treat rows as immutable. Unchanged dictionaries are shared across revisions."""

    stream: int
    revision: int
    rows: tuple[_Row, ...]
    _codec: "NamedCodec[_Row]"

    @property
    def checkpoint(self) -> Checkpoint:
        return Checkpoint(self.stream, self.revision, len(self.rows))

    def refresh(self, data: bytes) -> "Snapshot[_Row]":
        """Return a new snapshot only after validating the entire update."""
        revision, rows, _ = self._codec._replacement_rows(self, self.rows, data)
        return Snapshot(self.stream, revision, tuple(rows), self._codec)


@dataclass(frozen=True, slots=True, repr=False)
class _PortableBatch:
    frame: bytes
    offsets: memoryview

    def __len__(self):
        return len(self.offsets) - 1

    @property
    def layout(self):
        return self.frame[4]

    @property
    def allocated_bytes(self):
        return len(self.frame) + self.offsets.nbytes

    def _copy(self, positions, prefix):
        offsets = self.offsets
        start = offsets[0]
        size = 0
        for i in self.order(positions):
            size += offsets[i + 1] - offsets[i]
        _require(len(prefix) + start + size <= _LIMIT, "byte limit")
        src = memoryview(self.frame)
        out = bytearray(prefix)
        out.extend(src[:start])
        struct.pack_into("<II", out, len(prefix) + 16, len(positions), size)
        for i in positions:
            out.extend(src[offsets[i] : offsets[i + 1]])
        return bytes(out)

    def span(self, start, stop, identity):
        _require(0 <= start <= stop <= len(self), "page bounds")
        prefix = b"" if identity is None else _SNAPSHOT.pack(b"CSS1", *identity)
        begin = self.offsets[start]
        end = self.offsets[stop]
        header = self.offsets[0]
        _require(len(prefix) + header + end - begin <= _LIMIT, "byte limit")
        source = memoryview(self.frame)
        return b"".join(
            (
                prefix,
                source[:16],
                struct.pack("<II", stop - start, end - begin),
                source[24:header],
                source[begin:end],
            )
        )

    def select(self, positions):
        return self._copy(positions, b"")

    def replaced(self, positions, patch):
        offsets = self.offsets
        changed = patch.offsets
        size = len(self.frame) + len(patch.frame) - changed[0]
        last = -1
        same_widths = True
        for j, i in enumerate(self.order(positions)):
            _require(i > last, "replacement position")
            width = offsets[i + 1] - offsets[i]
            size -= width
            if same_widths and width != changed[j + 1] - changed[j]:
                same_widths = False
            last = i
        _require(size <= _LIMIT, "byte limit")
        if len(positions) == len(self):
            return patch
        updates = memoryview(patch.frame)
        if same_widths:
            out = bytearray(self.frame)
            for j, i in enumerate(positions):
                out[offsets[i] : offsets[i + 1]] = updates[changed[j] : changed[j + 1]]
            return _PortableBatch(bytes(out), memoryview(offsets))
        src = memoryview(self.frame)
        out = bytearray(src[: offsets[0]])
        ends = array("I", [len(out)])
        start = 0
        for j, i in enumerate(positions):
            delta = len(out) - offsets[start]
            out.extend(src[offsets[start] : offsets[i]])
            ends.extend(end + delta for end in offsets[start + 1 : i + 1])
            out.extend(updates[changed[j] : changed[j + 1]])
            ends.append(len(out))
            start = i + 1
        delta = len(out) - offsets[start]
        out.extend(src[offsets[start] :])
        ends.extend(end + delta for end in offsets[start + 1 :])
        struct.pack_into("<I", out, 20, size - offsets[0])
        return _PortableBatch(bytes(out), memoryview(ends.tobytes()).cast("I"))

    def snapshot(self, stream, revision, positions):
        return self._copy(positions, _SNAPSHOT.pack(b"CSS1", stream, revision))

    def changes(self, base, revision, positions, source):
        stream, prior, count = base
        prefix = bytearray(
            _DELTA.pack(b"CSD1", stream, prior, revision, count, len(positions))
        )
        previous = -1
        for i in positions:
            _require(type(i) is int and previous < i < count, "delta index")
            prefix.extend(_WORD.pack(i))
            previous = i
        return self._copy(positions if source is None else source, prefix)

    def order(self, positions):
        for i in positions:
            _require(type(i) is int and 0 <= i < len(self), "row position")
        return positions

    def page(self, order, start, stop, identity):
        prefix = b"" if identity is None else _SNAPSHOT.pack(b"CSS1", *identity)
        return self._copy(order[start:stop], prefix)


@dataclass(frozen=True, slots=True, repr=False)
class PreparedPages:
    """A frozen order over one prepared batch. Pages use strict half-open ranges."""

    _batch: _PortableBatch
    _order: tuple[int, ...] | range

    def __len__(self) -> int:
        return len(self._order)

    def _page(self, start, stop, identity):
        _require(
            type(start) is int
            and type(stop) is int
            and 0 <= start <= stop <= len(self),
            "page bounds",
        )
        if type(self._order) is range:
            base = self._order.start
            return self._batch.span(base + start, base + stop, identity)
        return self._batch.page(self._order, start, stop, identity)

    def frame(self, start: int, stop: int) -> bytes:
        """Write [start, stop) in the batch's original layout."""
        return self._page(start, stop, None)

    def snapshot(self, stream: int, revision: int, start: int, stop: int) -> bytes:
        """Write [start, stop) as a snapshot using a stream specific to that page."""
        _integer(stream, 0, _U64)
        _integer(revision, 0, _U64)
        return self._page(start, stop, (stream, revision))


@dataclass(frozen=True, slots=True, repr=False)
class PreparedBatch:
    """Immutable General or Compact records captured for repeated selection."""

    _schema: Schema
    _batch: _PortableBatch

    @property
    def layout(self) -> Layout:
        """The layout of the captured frame and every selected page."""
        return Layout(self._batch.layout)

    def __len__(self) -> int:
        return len(self._batch)

    @property
    def allocated_bytes(self) -> int:
        """Retained frame and offset bytes, including native spare capacity."""
        return self._batch.allocated_bytes

    def _positions(self, positions, *, bound=None):
        _require(
            type(positions) in (list, tuple, range), "expected list, tuple or range"
        )
        try:
            positions = _bounded_input(self._schema, positions, self._batch.layout)
        except OverflowError as exc:
            raise ValueError("row limit") from exc
        if type(positions) is range:
            if not positions:
                return range(0)
            bound = len(self) if bound is None else bound
            _require(
                0 <= positions[0] < bound and 0 <= positions[-1] < bound,
                "row position",
            )
            if positions.step == 1:
                return positions
        return tuple(positions)

    def select(self, positions: Sequence[int]) -> bytes:
        """Write authorized positions in the original layout, in order with repeats."""
        try:
            indices = self._positions(positions)
            if type(indices) is range:
                return self._batch.span(indices.start, indices.stop, None)
            return self._batch.select(indices)
        except (TypeError, OverflowError) as exc:
            raise ValueError("row position") from exc

    def changes(
        self,
        base: Checkpoint,
        revision: int,
        positions: Sequence[int],
        *,
        source_positions: Sequence[int] | None = None,
    ) -> bytes:
        """Replace increasing positions from General rows or a mapped selection."""
        _require(self.layout == Layout.GENERAL, "changes require General rows")
        _require(type(base) is Checkpoint, "expected checkpoint")
        _integer(revision, 0, _U64)
        if revision <= base.revision:
            raise SnapshotMismatch("revision must increase")
        if source_positions is None and len(self) != base.count:
            raise SnapshotMismatch("row count")
        self._schema.check(base.count, Layout.GENERAL)
        targets = self._positions(positions, bound=base.count)
        _require(len(targets) <= base.count, "delta count")
        sources = None
        if source_positions is not None:
            sources = tuple(self._positions(source_positions))
            _require(len(sources) == len(targets), "replacement count")
        try:
            return self._batch.changes(
                (base.stream, base.revision, base.count),
                revision,
                tuple(targets),
                sources,
            )
        except (TypeError, OverflowError) as exc:
            raise ValueError("invalid change type or range") from exc

    def replaced(
        self, positions: Sequence[int], patch: "PreparedBatch"
    ) -> "PreparedBatch":
        """Return an immutable batch with strictly increasing positions replaced."""
        _require(
            type(patch) is PreparedBatch
            and self._schema == patch._schema
            and self.layout == patch.layout
            and type(self._batch) is type(patch._batch),
            "replacement schema, layout or backend",
        )
        indices = self._positions(positions)
        _require(len(indices) == len(patch), "replacement count")
        if not indices:
            return self
        # A checked unit-step range of this length covers exactly [0, len).
        if type(indices) is range and len(indices) == len(self):
            return patch
        try:
            batch = self._batch.replaced(tuple(indices), patch._batch)
        except (TypeError, OverflowError) as exc:
            raise ValueError("replacement position") from exc
        return PreparedBatch(self._schema, batch)

    def pages(self, positions: Sequence[int]) -> PreparedPages:
        """Freeze an authorized selection once for repeated pages in this order."""
        try:
            indices = self._positions(positions)
            order = indices if type(indices) is range else self._batch.order(indices)
        except (TypeError, OverflowError) as exc:
            raise ValueError("row position") from exc
        return PreparedPages(self._batch, order)

    def snapshot(self, stream: int, revision: int, positions: Sequence[int]) -> bytes:
        """Write a snapshot. Change the stream when membership, order or scope changes."""
        _integer(stream, 0, _U64)
        _integer(revision, 0, _U64)
        try:
            indices = self._positions(positions)
            if type(indices) is range:
                return self._batch.span(indices.start, indices.stop, (stream, revision))
            return self._batch.snapshot(stream, revision, indices)
        except (TypeError, OverflowError) as exc:
            raise ValueError("invalid snapshot type or range") from exc


# Retained pages use a two-level directory. A sparse revision owns its changed
# blocks without keeping the old page or superseded row dictionaries alive.
_BLOCK_ROWS = 64


@dataclass(frozen=True, slots=True, repr=False, eq=False)
class _RowBlocks:
    count: int
    blocks: tuple[tuple[dict, ...], ...]

    def __len__(self):
        return self.count

    def __iter__(self):
        return chain.from_iterable(self.blocks)

    def replace(self, indices, replacements):
        # The decoder has checked that indices are increasing and in bounds.
        # Copy each touched block once, including the short last block.
        blocks = list(self.blocks)
        active = indices[0] // _BLOCK_ROWS
        part = list(blocks[active])
        for index, row in zip(indices, replacements, strict=True):
            block, offset = divmod(index, _BLOCK_ROWS)
            if block != active:
                blocks[active] = tuple(part)
                active = block
                part = list(blocks[active])
            part[offset] = row
        blocks[active] = tuple(part)
        return _RowBlocks(self.count, tuple(blocks))

    def copy_rows(self, start, stop):
        if stop == start + 1:
            block, offset = divmod(start, _BLOCK_ROWS)
            return [dict.copy(self.blocks[block][offset])]
        if start == 0 and stop == self.count:
            return list(map(dict.copy, self))
        rows = []
        while start < stop:
            block, offset = divmod(start, _BLOCK_ROWS)
            take = min(stop - start, _BLOCK_ROWS - offset)
            rows.extend(map(dict.copy, self.blocks[block][offset : offset + take]))
            start += take
        return rows


def _retain_rows(rows):
    if type(rows) is _RowBlocks:
        return rows
    n = len(rows)
    if n < 2 * _BLOCK_ROWS:
        return tuple(rows)
    return _RowBlocks(
        n, tuple(tuple(rows[i : i + _BLOCK_ROWS]) for i in range(0, n, _BLOCK_ROWS))
    )


@dataclass(frozen=True, slots=True, repr=False, eq=False)
class ReceivedSnapshot(Generic[_Row]):
    """One verified revision. Each copy gives the caller independent dictionaries."""

    checkpoint: Checkpoint
    __rows: tuple[dict, ...] | _RowBlocks

    @property
    def stream(self) -> int:
        return self.checkpoint.stream

    @property
    def revision(self) -> int:
        return self.checkpoint.revision

    def __len__(self) -> int:
        return self.checkpoint.count

    def copy_rows(self, start: int = 0, stop: int | None = None) -> list[_Row]:
        """Return a fresh list of rows from the strict half-open interval [start, stop)."""
        if stop is None:
            stop = len(self)
        _require(
            type(start) is int
            and type(stop) is int
            and 0 <= start <= stop <= len(self),
            "page bounds",
        )
        # All decoded cells are immutable, including bytes.
        if isinstance(self.__rows, _RowBlocks):
            return cast(list[_Row], self.__rows.copy_rows(start, stop))
        if stop == start + 1:
            return cast(list[_Row], [dict.copy(self.__rows[start])])
        return cast(list[_Row], list(map(dict.copy, self.__rows[start:stop])))


class SnapshotReceiver(Generic[_Row]):
    """Retain one decoded snapshot for a single authorized stream."""

    def __init__(self, codec: "NamedCodec[_Row]", stream: int, *, sparse: bool = False):
        _require(type(stream) is int and 0 <= stream <= _U64, "stream")
        _require(type(sparse) is bool, "sparse must be a bool")
        self.__sparse = sparse
        self.__codec = codec
        self.__stream = stream
        self.__lock = Lock()
        self.__state = None

    def accept(self, data: bytes) -> ReceivedSnapshot[_Row]:
        """Validate a full snapshot, exact repeat or delta. Serialize calls per stream."""
        return self.__accept(data, None)

    def accept_checked(
        self,
        data: bytes,
        verify: Callable[
            [
                ReceivedSnapshot[_Row] | None,
                ReceivedSnapshot[_Row],
                tuple[int, ...] | None,
            ],
            bool,
        ],
    ) -> ReceivedSnapshot[_Row]:
        """Require explicit approval before advancing, even on exact repeats.

        verify receives the prior page (or None), the candidate, and the
        replacement positions. A full page uses None. A repeat or an empty
        delta uses (). Only a synchronous True commits. Never publish inside
        the callback. Recheck authority and stream identity there.
        """
        _require(callable(verify), "expected verifier")
        return self.__accept(data, verify)

    def __accept(self, data: bytes, verify) -> ReceivedSnapshot[_Row]:
        _require(type(data) is bytes and len(data) <= _LIMIT, "expected bounded bytes")
        _require(self.__lock.acquire(blocking=False), "receiver busy")
        try:
            prior = None
            positions = None
            if self.__state is None:
                first = self.__codec.open(self.__stream, data)
                rows, checkpoint = first.rows, first.checkpoint
            else:
                retained_rows, repeat_packet, prior = self.__state
                if data == repeat_packet:
                    if verify is not None:
                        _require(verify(prior, prior, ()) is True, "snapshot rejected")
                    return prior
                revision, rows, changed = self.__codec._replacement_rows(
                    prior, retained_rows, data
                )
                if verify is not None and changed is not None:
                    positions = tuple(changed)
                checkpoint = Checkpoint(self.__stream, revision, len(rows))
            retained = _retain_rows(rows) if self.__sparse else tuple(rows)
            result: ReceivedSnapshot[_Row] = ReceivedSnapshot(checkpoint, retained)
            if verify is not None:
                _require(verify(prior, result, positions) is True, "snapshot rejected")
            self.__state = (
                retained,
                data if data.startswith(b"CSS1") else None,
                result,
            )
            return result
        finally:
            self.__lock.release()


class NamedCodec(Generic[_Row]):
    """Bind a trusted schema template to names in ascending field ID order."""

    def __init__(
        self,
        template: bytes,
        names: Sequence[str],
        *,
        backend="auto",
        integer_inputs: Sequence[str] = (),
    ):
        _require(type(template) is bytes, "expected template bytes")
        self._template = template
        self._schema = Schema.from_template(template)
        _require(not isinstance(names, str), "list of names required")
        self._names = tuple(names)
        _require(len(self._names) == len(self._schema.fields), "name count")
        for name in self._names:
            _require(
                type(name) is str
                and name not in _RESERVED_NAMES
                and not re.search(
                    r"[\x00-\x1f\x7f-\x9f\u2028\u2029\ud800-\udfff]", name
                ),
                "invalid field name",
            )
        _require(len(set(self._names)) == len(self._names), "duplicate name")
        _require(type(integer_inputs) in (tuple, list), "expected integer input names")
        self._integer_inputs = tuple(integer_inputs)
        doubles = {
            name
            for name, field in zip(self._names, self._schema.fields, strict=True)
            if field.kind == Kind.F64
        }
        _require(
            all(type(name) is str and name in doubles for name in self._integer_inputs),
            "expected F64 field",
        )
        _require(
            len(set(self._integer_inputs)) == len(self._integer_inputs),
            "duplicate integer input",
        )
        self._plan = _GeneralPlan(
            template[24:],
            sum(f.minimum(Layout.GENERAL) for f in self._schema.fields),
            _general_fields(self._schema, self._names),
            all(not f.mode and f.kind <= Kind.I64 for f in self._schema.fields),
        )
        _require(backend in ("auto", "portable", "native"), "unknown backend")
        self._native = None
        if backend != "portable":
            try:
                import _custom_serializer_native as native
            except ModuleNotFoundError as exc:
                if exc.name != "_custom_serializer_native" or backend == "native":
                    raise
            else:
                if getattr(native, "BACKEND_API", None) != 12:
                    raise ImportError("incompatible custom-serializer-native backend")
                self._native = native.Codec(
                    template,
                    self._names,
                    [name in self._integer_inputs for name in self._names],
                )

    @property
    def backend(self) -> str:
        """The backend for General, Compact and packed column operations."""
        return "native" if self._native is not None else "portable"

    def with_backend(self, backend: str) -> "NamedCodec[_Row]":
        """Bind the same trusted schema using auto, native or portable codecs."""
        return NamedCodec(
            self._template,
            self._names,
            backend=backend,
            integer_inputs=self._integer_inputs,
        )

    def with_integer_inputs(self, *names: str) -> "NamedCodec[_Row]":
        """Also accept exact built-in integers up to 2**53 - 1 in magnitude
        for only these F64 fields. No names restores strict float inputs.
        """
        return NamedCodec(
            self._template, self._names, backend=self.backend, integer_inputs=names
        )

    def _check_frame(self, data, expected, *, index):
        plan = self._plan
        layout, n, body = _frame_body(self._schema, data, plan)
        _require(layout == expected, "unexpected row layout")
        start = len(data) - len(body.buf)
        offsets = array("I", [start]) if index else None
        if layout == Layout.COMPACT:
            for _ in range(n):
                for field in self._schema.fields:
                    body.cell(field, layout, materialize=False)
                if offsets is not None:
                    offsets.append(start + body.pos)
            body.end()
        elif plan.integers:
            # Every complete integer slot is valid. No tags can intervene.
            _require(n * plan.minimum == len(body.buf), "integer payload length")
            if offsets is not None:
                offsets.extend(range(start + plan.minimum, len(data) + 1, plan.minimum))
        else:
            _general_rows(body, n, plan.fields, emit=False, offsets=offsets)
        return n, offsets

    def validate_frame(self, data: bytes, *, layout: Layout = Layout.GENERAL) -> int:
        """Check an entire General or explicit Compact frame and return the row count."""
        _require(type(data) is bytes, "expected immutable bytes")
        layout = _row_layout(layout)
        if self._native is not None:
            if layout is Layout.COMPACT:
                return self._native.validate_compact_frame(data)
            return self._native.validate_frame(data)
        return self._check_frame(data, layout, index=False)[0]

    def prepare_frame(
        self, data: bytes, *, layout: Layout = Layout.GENERAL
    ) -> PreparedBatch:
        """Check a General or explicit Compact frame and keep indexed, immutable bytes."""
        _require(type(data) is bytes, "expected immutable bytes")
        layout = _row_layout(layout)
        if self._native is not None:
            if layout is Layout.COMPACT:
                return PreparedBatch(
                    self._schema, self._native.prepare_compact_frame(data)
                )
            return PreparedBatch(self._schema, self._native.prepare_frame(data))
        _, offsets = self._check_frame(data, layout, index=True)
        batch = _PortableBatch(data, memoryview(offsets.tobytes()).cast("I"))
        return PreparedBatch(self._schema, batch)

    def prepare(
        self, rows: Sequence[_Row], *, layout: Layout = Layout.GENERAL
    ) -> PreparedBatch:
        """Capture every record once in General or Compact for repeated reads."""
        _require(type(rows) in (list, tuple), "expected list or tuple")
        layout = _row_layout(layout)
        if self._native is not None:
            try:
                if layout == Layout.COMPACT:
                    batch = self._native.prepare_compact(rows)
                else:
                    batch = self._native.prepare(rows)
                return PreparedBatch(self._schema, batch)
            except (TypeError, OverflowError) as exc:
                raise ValueError("invalid field type or range") from exc
        offsets = array("I")
        frame = _encode(
            self._schema,
            rows,
            layout,
            self._names,
            str,
            offsets=offsets,
            integer_inputs=self._integer_inputs,
        )
        batch = _PortableBatch(frame, memoryview(offsets.tobytes()).cast("I"))
        return PreparedBatch(self._schema, batch)

    def encode_columns(self, count: int, columns: Sequence[ColumnInput]) -> bytes:
        """Write Columnar from immutable buffers in ascending field ID order.

        Only present values go into the buffers. Inputs are in the field's
        wire units. The returned bytes are independent of the inputs.
        """
        _require(type(count) is int, "row count")
        self._schema.check(count, Layout.COLUMNAR)
        fields = self._schema.fields
        _require(type(columns) in (list, tuple), "expected list or tuple")
        if type(columns) is list:
            columns = tuple(columns[: len(fields) + 1])
        _require(len(columns) == len(fields), "column count")
        for field, column in zip(fields, columns, strict=True):
            _require(
                type(column) is ColumnInput
                and type(column.field_id) is int
                and column.field_id == field.id
                and type(column.kind) in (int, Kind)
                and column.kind == field.kind,
                "column schema",
            )
        if self._native is not None:
            try:
                return self._native.encode_columns(count, columns)
            except (TypeError, OverflowError) as exc:
                raise ValueError("invalid column input") from exc
        return _encode_columns(self._template, fields, count, columns)

    def encode(self, rows: Sequence[_Row], layout: Layout = Layout.GENERAL) -> bytes:
        """Write named records in the requested layout."""
        _require(type(rows) in (list, tuple), "expected list or tuple")
        _integer(layout, 1, 4)
        if self._native is not None:
            try:
                if layout == Layout.GENERAL:
                    return self._native.encode(rows)
                if layout == Layout.COMPACT:
                    return self._native.encode_compact(rows)
            except (TypeError, OverflowError) as exc:
                raise ValueError("invalid field type or range") from exc
        return _encode(
            self._schema,
            rows,
            layout,
            self._names,
            str,
            integer_inputs=self._integer_inputs,
        )

    def decode(self, data: bytes) -> list[_Row]:
        """Read named records from any layout of this schema."""
        return self._read(data, 0)

    def _read(self, data, offset):
        if self._native is not None and type(data) is bytes and len(data) > offset + 4:
            if data[offset + 4] == Layout.GENERAL:
                return self._native.decode(data, offset)
            if data[offset + 4] == Layout.COMPACT:
                return self._native.decode_compact(data, offset)
        return _decode(self._schema, memoryview(data)[offset:], self._names, self._plan)

    def snapshot(
        self,
        stream: int,
        revision: int,
        rows: Sequence[_Row],
        layout: Layout = Layout.GENERAL,
    ) -> bytes:
        """Write a complete snapshot of an authorized selection."""
        if (
            self._native is not None
            and (type(layout) is Layout or type(layout) is int)
            and type(stream) is int
            and type(revision) is int
        ):
            try:
                if layout == Layout.GENERAL:
                    return self._native.snapshot(stream, revision, rows)
                if layout == Layout.COMPACT:
                    return self._native.snapshot_compact(stream, revision, rows)
            except (TypeError, OverflowError) as exc:
                raise ValueError("invalid snapshot type or range") from exc
        Checkpoint(stream, revision, len(rows))
        frame = self.encode(rows, layout)
        _require(len(frame) + _SNAPSHOT.size <= _LIMIT, "byte limit")
        return _SNAPSHOT.pack(b"CSS1", stream, revision) + frame

    def open(self, stream: int, data: bytes) -> Snapshot[_Row]:
        """Open a full snapshot for an independently authorized stream."""
        revision, rows = self._open_rows(stream, data, None)
        return Snapshot(stream, revision, tuple(rows), self)

    def receiver(self, stream: int, *, sparse: bool = False) -> SnapshotReceiver[_Row]:
        """Create a receiver for one stream. Discard it on any scope change.

        Set sparse=True for frequent small changes to large pages. Sharing
        groups of unchanged rows can cost extra on initial or dense updates.
        Both modes keep old revisions readable and validate the same bytes.
        """
        return SnapshotReceiver(self, stream, sparse=sparse)

    def _open_rows(self, stream, data, previous):
        _integer(stream, 0, _U64)
        _require(len(data) <= _LIMIT, "byte limit")
        src = _Reader(data)
        magic, actual, revision = _SNAPSHOT.unpack(src.take(_SNAPSHOT.size))
        _require(magic == b"CSS1", "snapshot signature")
        frame = src.buf[src.pos :]
        _require(len(frame) >= _HEADER.size, "short frame")
        if actual != stream or (
            previous is not None
            and (
                revision <= previous.revision
                or _WORD.unpack_from(frame, 16)[0] != previous.count
            )
        ):
            raise SnapshotMismatch("incompatible snapshot")
        return revision, self._read(data, src.pos)

    def _replacement_rows(self, current, rows, data):
        if data[:4] != b"CSD1":
            revision, replacement = self._open_rows(
                current.stream, data, current.checkpoint
            )
            return revision, replacement, None
        return _apply_delta(
            self._schema,
            current.stream,
            current.revision,
            rows,
            data,
            self._names,
            self,
        )

    def changes(
        self, base: Checkpoint, revision: int, replacements: Sequence[tuple[int, _Row]]
    ) -> bytes:
        """Write sorted, unique row replacements from an exact checkpoint."""
        _integer(revision, 0, _U64)
        if revision <= base.revision:
            raise SnapshotMismatch("revision must increase")
        _require(type(replacements) in (list, tuple), "expected list or tuple")
        if self._native is not None:
            try:
                return self._native.changes(
                    base.stream, base.revision, base.count, revision, replacements
                )
            except (TypeError, OverflowError) as exc:
                raise ValueError("invalid change type or range") from exc
        self._schema.check(base.count, Layout.GENERAL)
        _require(len(replacements) <= base.count, "delta count")
        prefix = bytearray(
            _DELTA.pack(
                b"CSD1",
                base.stream,
                base.revision,
                revision,
                base.count,
                len(replacements),
            )
        )
        rows = []
        previous = -1
        for pair in replacements:
            _require(
                type(pair) in (list, tuple) and len(pair) == 2,
                "expected position and record",
            )
            i, row = pair
            _require(type(i) is int, "expected integer position")
            _integer(i, previous + 1, base.count - 1)
            prefix.extend(_WORD.pack(i))
            previous = i
            rows.append(row)
        _require(len(rows) == len(replacements), "delta count")
        frame = self.encode(rows)
        _require(len(prefix) + len(frame) <= _LIMIT, "byte limit")
        return bytes(prefix) + frame
