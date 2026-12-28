"""Exercise a generated module from an independent consumer directory."""

import struct
import sys
from pathlib import Path

from entry import codec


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
                    reader.accept(data)
                except ValueError:
                    assert reader.accept(packet) is prior
                else:
                    raise AssertionError("receiver accepted a rejected update")
        else:
            result = codec.snapshot(page.stream, page.revision, page.rows)
            received = reader.accept(data)
            assert received.checkpoint == page.checkpoint
            assert codec.snapshot(915, page.revision, received.copy_rows()) == result
            assert prior.copy_rows() == original
        sys.stdout.buffer.write(len(result).to_bytes(4, "little") + result)
    assert first.revision == 17 and first.rows[1]["note"] is None


if __name__ == "__main__":
    main()
