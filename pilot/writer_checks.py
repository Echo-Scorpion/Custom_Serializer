"""Independent checks for the two fixed synthetic writer schemas only."""

from struct import Struct

from json_rows import validate_rows

# ID order in the generated schema. Each pair is (kind, width or text limit).
TEXT, U32, U16, BOOL = 12, 3, 2, 11
FIELDS = (
    (TEXT, 12),
    (TEXT, 72),
    (TEXT, 12),
    (TEXT, 20),
    (U32, 4),
    (U32, 4),
    (U32, 4),
    (U32, 4),
    (U16, 2),
    (U32, 4),
    (BOOL, 1),
    (U32, 4),
    (TEXT, 48),
)
WORD = Struct("<I")


def require(ok):
    if not ok:
        raise ValueError("invalid synthetic input")


def count(n, width):
    require(type(n) is int and 0 <= n <= 100_000 and n * width <= 1_000_000)


def validate_columns(shape, n, columns):
    width = 1 if shape == "key" else len(FIELDS)
    count(n, width)
    require(len(columns) == width)
    for i, column in enumerate(columns, 1):
        kind, limit = FIELDS[i - 1]
        field, actual, values, offsets, tags = column
        require(
            type(field) is int
            and field == i
            and actual == kind
            and type(values) is bytes
        )
        present = n
        if tags is not None:
            require(type(tags) is bytes and len(tags) == n)
            present = tags.count(2)
            legal = present
            if i >= 12:
                legal += tags.count(1)
            if i == 13:
                legal += tags.count(0)
            require(legal == n)
        if kind != TEXT:
            require(offsets is None and len(values) == present * limit)
            if kind == BOOL:
                require(max(values, default=0) <= 1)
            continue
        require(
            type(offsets) is bytes
            and len(offsets) == 4 * (present + 1)
            and offsets[:4] == b"\0\0\0\0"
            and len(values) <= present * limit
        )
        # One bounded UTF-8 pass. Reject a split inside a code point.
        values.decode("utf-8")
        start = 0
        for (end,) in WORD.iter_unpack(memoryview(offsets)[4:]):
            if not (0 <= end - start <= limit and end <= len(values)) or (
                end < len(values) and values[end] & 0xC0 == 0x80
            ):
                raise ValueError("invalid text boundary")
            start = end
        require(start == len(values))


def validate_refresh(stream, base, n, revision, rows, edits):
    # The controls share the exact integer subset of Python and JS numbers.
    require(type(stream) is int and 0 <= stream < 2**53)
    require(type(revision) is int and 0 <= revision < 2**53)
    if edits is None:
        validate_rows("stock", rows)
        return
    count(n, len(FIELDS))
    require(type(base) is int and 0 <= base < revision)
    require(type(edits) is list and len(edits) <= n)
    last = -1
    changed = []
    for i, value in edits:
        require(type(i) is int and last < i < n)
        changed.append(value)
        last = i
    validate_rows("stock", changed)
