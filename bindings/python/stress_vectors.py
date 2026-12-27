"""Deterministic additional conformance cases for the shared vector schema."""

import math
import random
import struct

from custom_serializer import encode
from test_vectors import SCHEMA


def generated(batches=3000):
    # A fresh local generator keeps replays independent of previous test calls.
    randomizer = random.Random(0x43534631)
    header = 24 + 12 * len(SCHEMA.fields)

    def integer(bits, signed):
        lower = -(2 ** (bits - 1)) if signed else 0
        upper = lower + 2**bits - 1
        return randomizer.choice(
            [
                lower,
                lower + 1,
                upper,
                upper - 1,
                0,
                1,
                randomizer.randint(lower, upper),
                randomizer.randint(lower, upper),
            ]
        )

    def floating(fmt):
        n = struct.calcsize(fmt)
        while True:
            raw = randomizer.choice(
                [
                    bytes(n),
                    bytes([1]) + bytes(n - 1),
                    bytes(n - 1) + b"\x80",
                    randomizer.randbytes(n),
                    randomizer.randbytes(n),
                ]
            )
            value = struct.unpack("<" + fmt, raw)[0]
            if math.isfinite(value):
                return value

    def text_field(n):
        prefix = randomizer.choice(
            ["", "\x00", "\ufeff", "文", "e\u0301", "💡", "ñ", "Δ", "🧰"]
        )
        size = n - len(prefix.encode())
        return prefix + "Z" * randomizer.choice([0, size, randomizer.randint(0, size)])

    def row():
        values = {
            1: text_field(16),
            2: integer(64, True),
            3: integer(64, False),
            4: floating("d"),
            7: randomizer.choice([True, False, None]),
            8: randomizer.randbytes(randomizer.randint(0, 5)),
            9: floating("f"),
        }
        if randomizer.getrandbits(1):
            values[6] = randomizer.choice([None, text_field(19)])
        for i, bits in enumerate([8, 16, 32]):
            values[10 + i] = integer(bits, False)
            values[13 + i] = integer(bits, True)
        return values

    for n in range(batches):
        rows = [row() for _ in range(randomizer.randint(1, 6))]
        for layout in range(1, 5):
            original = encode(SCHEMA, rows, layout)
            label = f"batch {n} layout {layout}"
            yield label, original, True
            for mode in range(6):
                m = bytearray(original)
                i = randomizer.randrange(header, len(m))
                if mode == 0:
                    m[i] ^= randomizer.randint(1, 255)
                elif mode == 1:
                    del m[i : i + randomizer.randint(1, 8)]
                elif mode == 2:
                    m[i:i] = randomizer.randbytes(randomizer.randint(1, 8))
                elif mode == 3:
                    m[i : i + 4] = bytes([255]) * 4
                elif mode == 4:
                    m[16:20] = struct.pack(
                        "<I", randomizer.choice([0, 1, 2, 3, 5, 64, 2**32 - 1])
                    )
                else:
                    m[i : i + 8] = randomizer.randbytes(8)
                m[20:24] = struct.pack("<I", len(m) - header)
                yield f"{label} mutation {mode}", bytes(m), False
