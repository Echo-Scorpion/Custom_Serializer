"""Independent JSON and MessagePack receivers for the fixed synthetic pilot only."""

import json
from dataclasses import dataclass
from itertools import chain
from threading import Lock

from json_rows import typed_converters, typed_row, validate_rows


def require(value):
    if not value:
        raise ValueError("invalid refresh")


def typed(fmt):
    import msgspec

    item = typed_row("stock")

    class Full(msgspec.Struct, forbid_unknown_fields=True):
        stream: int
        revision: int
        rows: list[item]

    class Delta(msgspec.Struct, forbid_unknown_fields=True):
        stream: int
        base: int
        revision: int
        count: int
        changes: list[tuple[int, item]]

    lib = msgspec.json if fmt == "msgspec" else msgspec.msgpack
    decoders = (lib.Decoder(Full).decode, lib.Decoder(Delta).decode)

    _, row = typed_converters("stock")

    def decode(data, delta):
        value = decoders[delta](data)
        message = msgspec.structs.asdict(value)
        if delta:
            message["changes"] = [(i, row(r)) for i, r in value.changes]
        else:
            message["rows"] = [row(r) for r in value.rows]
        return message

    return lib.encode, decode


def codecs(fmt):
    if fmt in ("msgspec", "msgpack"):
        return typed(fmt)
    if fmt == "orjson":
        import orjson

        dumps, loads = orjson.dumps, orjson.loads
    else:

        def dumps(value):
            return json.dumps(
                value, ensure_ascii=False, allow_nan=False, separators=(",", ":")
            ).encode()

        loads = json.loads

    def decode(data, delta):
        message = loads(data)
        require(type(message) is dict)
        if delta:
            pairs = message.get("changes")
            require(
                type(pairs) is list
                and all(type(p) is list and len(p) == 2 for p in pairs)
            )
            rows = [row for _, row in pairs]
        else:
            rows = message.get("rows")
        validate_rows("stock", rows)
        return message

    return dumps, decode


@dataclass(frozen=True, slots=True, eq=False, repr=False)
class Page:
    stream: int
    revision: int
    _rows: tuple[dict, ...]

    @classmethod
    def capture(cls, stream, revision, rows):
        return cls(stream, revision, tuple(rows))

    def __len__(self):
        return len(self._rows)

    def copy_rows(self, start=0, stop=None):
        stop = len(self) if stop is None else stop
        require(type(start) is type(stop) is int and 0 <= start <= stop <= len(self))
        if stop == start + 1:
            return [dict.copy(self._rows[start])]
        return list(map(dict.copy, self._rows[start:stop]))

    def replaced(self, version, changes):
        rows, indices = patched(self._rows, changes, len(self._rows))
        return Page(self.stream, version, tuple(rows)), indices


def patched(previous, changes, n):
    if not changes:
        return previous, ()
    rows = [None] * n if len(changes) == n else list(previous)
    indices = []
    last = -1
    for i, value in changes:
        require(type(i) is int and last < i < n)
        rows[i] = value
        indices.append(i)
        last = i
    return rows, tuple(indices)


_GROUP_ROWS = 64


@dataclass(frozen=True, slots=True, eq=False, repr=False)
class SharedPage:
    """Independent control with the same opportunity to reuse untouched rows."""

    stream: int
    revision: int
    _blocks: tuple[tuple[dict, ...], ...]
    _count: int

    @classmethod
    def capture(cls, stream, revision, rows):
        blocks = tuple(
            tuple(rows[i : i + _GROUP_ROWS]) for i in range(0, len(rows), _GROUP_ROWS)
        )
        return cls(stream, revision, blocks, len(rows))

    def __len__(self):
        return self._count

    def copy_rows(self, start=0, stop=None):
        stop = self._count if stop is None else stop
        require(type(start) is type(stop) is int and 0 <= start <= stop <= self._count)
        if stop == start + 1:
            return [dict.copy(self._blocks[start // _GROUP_ROWS][start % _GROUP_ROWS])]
        if start == 0 and stop == self._count:
            return list(map(dict.copy, chain.from_iterable(self._blocks)))
        return [
            dict.copy(self._blocks[i // _GROUP_ROWS][i % _GROUP_ROWS])
            for i in range(start, stop)
        ]

    def replaced(self, version, changes):
        if not changes:
            return SharedPage(self.stream, version, self._blocks, self._count), ()
        if len(changes) * 8 >= self._count:
            rows, indices = patched(
                chain.from_iterable(self._blocks), changes, self._count
            )
            return self.capture(self.stream, version, rows), indices
        # Change each touched block only once. Mutations are private until
        # approval, even if validation fails partway through the list.
        blocks = list(self._blocks)
        indices = []
        last = -1
        for i, value in changes:
            require(type(i) is int and last < i < self._count)
            group, offset = divmod(i, _GROUP_ROWS)
            if group != last // _GROUP_ROWS:
                if last != -1:
                    blocks[last // _GROUP_ROWS] = tuple(blocks[last // _GROUP_ROWS])
                blocks[group] = list(blocks[group])
            blocks[group][offset] = value
            last = i
            indices.append(i)
        blocks[last // _GROUP_ROWS] = tuple(blocks[last // _GROUP_ROWS])
        return SharedPage(self.stream, version, tuple(blocks), self._count), tuple(
            indices
        )


class Reference:
    """The trusted operation indicates whether to expect changes or a full page."""

    def __init__(self, stream, decode, *, sparse=False):
        self.page = SharedPage.capture if sparse else Page.capture
        self.stream = stream
        self.decode = decode
        self.lock = Lock()
        self.current = self.packet = None

    def accept(self, data, verify, delta):
        require(type(data) is bytes and len(data) <= 64 << 20)
        require(self.lock.acquire(blocking=False))
        try:
            prior = self.current
            if not delta and prior is not None and data == self.packet:
                require(verify(prior, prior, ()) is True)
                return prior
            message = self.decode(data, delta)
            version = message.get("revision")
            require(
                type(message.get("stream")) is int
                and message["stream"] == self.stream
                and type(version) is int
                and 0 <= version < 2**53
                and (prior is None or version > prior.revision)
            )
            indices = None
            if delta:
                require(
                    prior is not None
                    and len(message) == 5
                    and type(message.get("base")) is int
                    and message["base"] == prior.revision
                    and type(message.get("count")) is int
                    and message["count"] == len(prior)
                    and len(message["changes"]) <= len(prior)
                )
                page, indices = prior.replaced(version, message["changes"])
            else:
                rows = message["rows"]
                require(
                    len(message) == 3
                    and type(rows) is list
                    and len(rows) <= 100000
                    and len(rows) * 13 <= 1000000
                    and (prior is None or len(rows) == len(prior))
                )
                page = self.page(self.stream, version, rows)
            require(verify(prior, page, indices) is True)
            self.current = page
            self.packet = None if delta else data
            return page
        finally:
            self.lock.release()
