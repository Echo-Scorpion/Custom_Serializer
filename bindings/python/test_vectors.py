"""Cross-check each field independently of the Rust implementation."""

import math
import sys
from pathlib import Path

from custom_serializer import Field, NamedCodec, Schema, apply_delta, decode, encode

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


def reject(f, *args, **kwargs):
    try:
        f(*args, **kwargs)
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
    short = bytearray(vectors["Fixed"][:-1])
    short[20:24] = (len(short) - 24 - 12 * len(SCHEMA.fields)).to_bytes(4, "little")
    try:
        decode(SCHEMA, bytes(short))
    except ValueError as exc:
        assert str(exc) == "fixed payload length"
    else:
        raise AssertionError("undersized fixed frame")
    delta = vectors["Delta"]
    revision, next_rows = apply_delta(SCHEMA, 915, 17, ROWS, delta)
    assert revision == 19 and next_rows == [ROWS[0], {**ROWS[1], 6: "Revised"}, ROWS[2]]
    assert ROWS[1][6] is None
    reject(apply_delta, SCHEMA, 915, 19, next_rows, delta)
    for n in range(len(delta)):
        reject(apply_delta, SCHEMA, 915, 17, ROWS, delta[:n])
    print("Python verified four layouts, delta, limits and all truncations")


def check_corpus():
    relay = NamedCodec(encode(SCHEMA, []), [f"field{f.id}" for f in SCHEMA.fields])
    stream = sys.stdin.buffer
    verdicts = []
    while prefix := stream.read(4):
        n = int.from_bytes(prefix, "little")
        assert len(prefix) == 4 and n <= 8192 and len(verdicts) < 100_000
        data = stream.read(n)
        assert len(data) == n
        try:
            result = decode(SCHEMA, data)
        except ValueError:
            if len(data) > 4 and data[4] in (1, 4):
                reject(relay.decode, data)
                reject(relay.validate_frame, data, layout=data[4])
                reject(relay.prepare_frame, data, layout=data[4])
            verdicts.append("0")
        else:
            assert encode(SCHEMA, result, data[4]) == data
            if data[4] in (1, 4):
                assert relay.validate_frame(data, layout=data[4]) == len(result)
                batch = relay.prepare_frame(data, layout=data[4])
                assert batch.select(range(len(result))) == data
                assert relay.encode(relay.decode(data), data[4]) == data
            verdicts.append("1")
    print("".join(verdicts))


if __name__ == "__main__":
    if "--corpus" in sys.argv:
        check_corpus()
    else:
        main()
