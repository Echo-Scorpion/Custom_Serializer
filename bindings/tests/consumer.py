"""Exercise a generated module from an independent consumer directory."""

import struct
import sys
from pathlib import Path

from entry import codec


def packed_frame():
    # Build all columns independently of the row reader and reference bytes.
    from custom_serializer import ColumnInput, Kind

    columns = (
        ColumnInput(
            1,
            Kind.TEXT,
            "0001-Ø\ufeff中\0💡".encode(),
            struct.pack("<4I", 0, 7, 18, 18),
        ),
        ColumnInput(2, Kind.I64, struct.pack("<3q", -(2**63), 2**63 - 1, -1)),
        ColumnInput(3, Kind.U64, struct.pack("<3Q", 2**64 - 1, 0, 128)),
        ColumnInput(4, Kind.F64, struct.pack("<3d", -0.0, 0.125, 123.5)),
        ColumnInput(
            6, Kind.TEXT, b"01.2300", struct.pack("<2I", 0, 7), bytes([0, 1, 2])
        ),
        ColumnInput(7, Kind.BOOL, bytes([0, 1]), tags=bytes([2, 1, 2])),
        ColumnInput(
            8,
            Kind.BYTES,
            bytes([0, 255, 3, 1, 2, 3, 4, 5]),
            struct.pack("<4I", 0, 3, 3, 8),
        ),
        ColumnInput(9, Kind.F32, struct.pack("<3f", -1.25, 0, 3.25)),
        ColumnInput(10, Kind.U8, bytes([255, 0, 1])),
        ColumnInput(11, Kind.U16, struct.pack("<3H", 65535, 256, 42)),
        ColumnInput(12, Kind.U32, struct.pack("<3I", 2**32 - 1, 127, 128)),
        ColumnInput(13, Kind.I8, struct.pack("<3b", -128, 127, 0)),
        ColumnInput(14, Kind.I16, struct.pack("<3h", -32768, 324, 0)),
        ColumnInput(15, Kind.I32, struct.pack("<3i", -(2**31), -8910, 0)),
    )
    return codec.encode_columns(3, columns)


def _unexpected_callback():
    raise AssertionError("invalid update reached application check")


def main():
    layouts = ("General", "Fixed", "Columnar", "Compact")
    frames = {
        name: bytes.fromhex(data)
        for name, data in (
            line.split()
            for line in Path("v1.txt").read_text(encoding="ascii").splitlines()
        )
    }
    assert codec.encode([]) == frames["Template"]
    original = codec.decode(frames["General"])
    packed = packed_frame()
    assert packed == frames["Columnar"]
    assert codec.decode(packed) == original
    Path("columns.bin").write_bytes(packed)
    assert codec.validate_frame(frames["General"]) == len(original)
    assert original[0]["code"] == "0001-Ø"
    assert original[0]["price"] == 2**64 - 1
    assert "note" not in original[0] and original[1]["note"] is None
    assert original[2]["note"] == "01.2300"
    assert original[0]["bytes"] == bytes([0, 255, 3])
    prefix = struct.pack("<4sQQ", b"CSS1", 915, 17)
    for layout, name in enumerate(layouts, 1):
        assert codec.encode(original, layout) == frames[name]
        assert codec.snapshot(915, 17, original, layout) == prefix + frames[name]
        assert codec.open(915, prefix + frames[name]).rows == tuple(original)
    packet = prefix + frames["General"]
    first = codec.open(915, packet)
    batch = codec.prepare(original)
    assert batch.select([2, 0, 2]) == codec.encode([original[i] for i in (2, 0, 2)])
    Path("prepared.bin").write_bytes(batch.snapshot(916, 2**64 - 1, (2, 0, 2)))
    compact = codec.prepare(original, layout=4)
    assert compact.select(range(3)) == frames["Compact"]
    assert codec.validate_frame(frames["Compact"], layout=4) == len(original)
    checked = codec.prepare_frame(frames["Compact"], layout=4)
    assert checked.select([2, 0, 2]) == compact.select([2, 0, 2])
    Path("prepared-compact.bin").write_bytes(
        compact.pages([2, 0, 2]).snapshot(916, 2**64 - 1, 0, 3)
    )
    assert (
        codec.prepare_frame(frames["General"]).snapshot(916, 2**64 - 1, (2, 0, 2))
        == Path("prepared.bin").read_bytes()
    )
    updated = {**original[1], "note": "Revised"}
    revised = batch.replaced([1], codec.prepare([updated]))
    assert revised.select(range(3)) == codec.encode([original[0], updated, original[2]])
    Path("revised.bin").write_bytes(revised.snapshot(915, 19, range(3)))
    assert codec.changes(first.checkpoint, 19, [(1, updated)]) == frames["Delta"]
    assert revised.changes(first.checkpoint, 19, [1]) == frames["Delta"]
    assert (
        codec.prepare([updated]).changes(
            first.checkpoint, 19, [1], source_positions=[0]
        )
        == frames["Delta"]
    )
    assert first.refresh(frames["Delta"]).rows[1] == updated
    approved = codec.receiver(915)
    previous = approved.accept_checked(
        packet,
        lambda old, new, changed: (
            old is None and new.revision == 17 and changed is None
        ),
    )
    try:
        approved.accept_checked(frames["Delta"], lambda *_: False)
    except ValueError:
        assert approved.accept(packet) is previous
    else:
        raise AssertionError("rejected replacement advanced state")
    recovered = approved.accept_checked(
        frames["Delta"],
        lambda old, new, changed: (
            old is previous and new.revision == 19 and changed == (1,)
        ),
    )
    assert recovered.copy_rows(1, 2) == [updated]
    stream = sys.stdin.buffer
    while length := stream.read(4):
        n = int.from_bytes(length, "little")
        assert len(length) == 4 and n <= 8192
        data = stream.read(n)
        assert len(data) == n
        reader = codec.receiver(915)
        prior = reader.accept(packet)
        assert reader.accept(bytes(bytearray(packet))) is prior
        try:
            page = first.refresh(data)
        except ValueError:
            result = b""
            if data != packet:
                try:
                    reader.accept_checked(data, lambda *_: _unexpected_callback())
                except ValueError:
                    assert reader.accept(packet) is prior
                else:
                    raise AssertionError("receiver accepted a rejected update")
        else:
            result = codec.snapshot(page.stream, page.revision, page.rows)
            expected = (
                tuple(i for i, row in enumerate(page.rows) if row is not first.rows[i])
                if data[:4] == b"CSD1"
                else None
            )
            received = reader.accept_checked(
                data,
                lambda old, new, positions, wanted=expected: (
                    old is not None
                    and new.revision > old.revision
                    and positions == wanted
                ),
            )
            assert received.checkpoint == page.checkpoint
            assert codec.snapshot(915, page.revision, received.copy_rows()) == result
            assert prior.copy_rows() == original
        sys.stdout.buffer.write(len(result).to_bytes(4, "little") + result)
    assert first.revision == 17 and first.rows[1]["note"] is None


if __name__ == "__main__":
    main()
