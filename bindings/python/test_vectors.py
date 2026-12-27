"""Cross-check each field independently of the Rust implementation."""

import math
from pathlib import Path

from custom_serializer import Field, Schema, apply_delta, decode, encode

SCHEMA = Schema(
    413,
    2,
    (
        Field(1, 12, max_len=16, tag=12),
        Field(2, 8),
        Field(3, 4),
        Field(4, 10),
        Field(6, 12, 2, 19),
        Field(7, 11, 1),
        Field(8, 13, max_len=5),
        Field(9, 9),
        Field(10, 1),
        Field(11, 2),
        Field(12, 3),
        Field(13, 5),
        Field(14, 6),
        Field(15, 7),
    ),
)
ROWS = [
    {
        1: "0001-Ø",
        2: -(2**63),
        3: 2**64 - 1,
        4: -0.0,
        7: False,
        8: bytes([0, 255, 3]),
        9: -1.25,
        10: 255,
        11: 65535,
        12: 2**32 - 1,
        13: -128,
        14: -32768,
        15: -(2**31),
    },
    {
        1: "\ufeff中\0💡",
        2: 2**63 - 1,
        3: 0,
        4: 0.125,
        6: None,
        7: None,
        8: b"",
        9: 0.0,
        10: 0,
        11: 256,
        12: 127,
        13: 127,
        14: 324,
        15: -8910,
    },
    {
        1: "",
        2: -1,
        3: 128,
        4: 123.5,
        6: "01.2300",
        7: True,
        8: bytes(range(1, 6)),
        9: 3.25,
        10: 1,
        11: 42,
        12: 128,
        13: 0,
        14: 0,
        15: 0,
    },
]


def reject(f, *args):
    try:
        f(*args)
    except ValueError:
        return
    raise AssertionError("invalid frame accepted")


def main():
    files = Path(__file__).resolve().parents[2] / "vectors" / "v1.txt"
    vectors = {
        name: bytes.fromhex(payload)
        for name, payload in (
            line.split() for line in files.read_text(encoding="ascii").splitlines()
        )
    }
    template = encode(SCHEMA, [], 1)
    assert template == vectors["Template"]
    assert Schema.from_template(template) == SCHEMA
    for invalid in [
        template[:23],
        template[:-1],
        template + b"!",
        vectors["General"],
        encode(SCHEMA, [], 2),
        template[:26] + b"\xff" + template[27:],
    ]:
        reject(Schema.from_template, invalid)
    for layout, name in enumerate(["General", "Fixed", "Columnar", "Compact"], 1):
        b = vectors[name]
        decoded = decode(SCHEMA, b)
        assert decoded == ROWS
        assert math.copysign(1, decoded[0][4]) < 0
        assert encode(SCHEMA, ROWS, layout) == b
        assert decode(SCHEMA, encode(SCHEMA, [], layout)) == []
        for n in range(len(b)):
            reject(decode, SCHEMA, b[:n])
        reject(decode, SCHEMA, b + b"\0")
        reject(decode, SCHEMA, b[:16] + b"\xff" * 4 + b[20:])
        reject(encode, SCHEMA, [{**ROWS[0], 3: 2**64}], layout)
        reject(encode, SCHEMA, [{**ROWS[0], 7: 1}], layout)
        reject(encode, SCHEMA, [{**ROWS[0], 1: "💡" * 5}], layout)
        reject(encode, SCHEMA, [{**ROWS[0], 999: "extra"}], layout)
        reject(encode, SCHEMA, [{**ROWS[0], 4: float("nan")}], layout)
    delta = vectors["Delta"]
    revision, next_rows = apply_delta(SCHEMA, 915, 17, ROWS, delta)
    assert revision == 19 and next_rows == [ROWS[0], {**ROWS[1], 6: "Revised"}, ROWS[2]]
    assert ROWS[1][6] is None
    reject(apply_delta, SCHEMA, 915, 19, next_rows, delta)
    for n in range(len(delta)):
        reject(apply_delta, SCHEMA, 915, 17, ROWS, delta[:n])
    print("Python verified four layouts, delta, limits and all truncations")


if __name__ == "__main__":
    main()
