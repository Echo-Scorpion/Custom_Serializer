"""Isolate checked row operations from IPC and compare exact output bytes."""

import hashlib
import json
import random
import sys
from pathlib import Path
from time import perf_counter_ns

from custom_serializer import Layout
from json_rows import json_codec
from key import codec as key
from producer import generated, records


def fixture(plan):
    data = []
    for shape, count in plan["scenarios"]:
        source = records(count)
        if shape == "key":
            source = [{"sku": row["sku"]} for row in source]
        # Include one repeated position, a reversed endpoint and a stride
        # coprime to each source length. Both runtimes use these exact inputs.
        scatter = [count - 1 - i * 137 % count for i in range(min(200, count))]
        scatter[-1] = scatter[0]
        width = min(500, count)
        start = (count - width) // 2
        data.append(
            dict(
                shape=shape,
                source=source,
                scatter=scatter,
                start=start,
                stop=start + width,
            )
        )
    Path("fixture.json").write_text(json.dumps(data), encoding="ascii")


class Binary:
    def __init__(self, shape, backend, layout):
        self.codec = (key if shape == "key" else generated).with_backend(backend)
        assert self.codec.backend == backend
        self.layout = layout

    def encode(self, rows):
        return self.codec.encode(rows, self.layout)

    def decode(self, data):
        return self.codec.decode(data)

    def validate(self, data):
        return self.codec.validate_frame(data, layout=self.layout)

    def prepare(self, rows):
        return self.codec.prepare(rows, layout=self.layout)

    def capture(self, data):
        return self.codec.prepare_frame(data, layout=self.layout)

    def snapshot(self, stream, revision, rows):
        return self.codec.snapshot(stream, revision, rows, self.layout)


def reader(route, shape):
    backend, kind = route.split("-")
    if kind in ("general", "compact"):
        layout = Layout.GENERAL if kind == "general" else Layout.COMPACT
        return Binary(shape, "native" if backend == "native" else "portable", layout)
    return json_codec(shape, kind)


def check_input(codec, source):
    # Retain the exact UTF-8 payload, including optional character escapes.
    tricky = [dict(source[0], sku='},{"sku":'), source[1]]
    raw = codec.encode(tricky).replace(b"P-", b"\\u0050-")
    assert b"\\u0050-" in raw
    assert codec.capture(raw).pages(range(2)).frame(0, 2) == raw
    # All controls receive trusted values on write. Check their readers
    # against bad values in the very last row, outside many selections.
    for change in ({"sku": "💡" * 4}, {"sku": None}, {"extra": 1}):
        invalid = codec.encode(source[:-1] + [dict(source[-1], **change)])
        reject(codec, invalid)
    if "on_hand" in source[0]:
        for change in (
            {"lead_days": 65536},
            {"on_hand": True},
            {"counted_day": -1},
            {"note": 1},
            {"active": 0},
        ):
            reject(codec, codec.encode(source[:-1] + [dict(source[-1], **change)]))


def reject(codec, data):
    for check in (codec.validate, codec.capture, codec.decode):
        try:
            check(data)
        except ValueError:
            continue
        raise AssertionError("reader accepted invalid input")


def cases(route, shape, source, scatter, start, stop):
    codec = reader(route, shape)
    count = len(source)
    frame = codec.encode(source)
    if count == 16 and not isinstance(codec, Binary):
        check_input(codec, source)
    reject(codec, frame[:-1])
    reject(codec, frame + b"!")

    def ordered(batch):
        return batch, batch.pages(range(count)), batch.pages(scatter)

    def prepare():
        return ordered(codec.prepare(source))

    def capture():
        return ordered(codec.capture(frame))

    batch, full, chosen = prepare()
    window = source[start:stop]
    scattered = [source[i] for i in scatter]
    first = codec.snapshot(71, 3, window)
    second = codec.snapshot(72, 3, scattered)
    tasks = [
        ("encode", lambda: codec.encode(source), frame),
        ("decode", lambda: codec.decode(frame), frame),
        ("validate", lambda: codec.validate(frame), frame),
        ("prepare", prepare, frame),
        ("capture", capture, frame),
        ("fresh_window", lambda: codec.snapshot(71, 3, window), first),
        ("window", lambda: full.snapshot(71, 3, start, stop), first),
        ("fresh_scatter", lambda: codec.snapshot(72, 3, scattered), second),
        ("scatter", lambda: chosen.snapshot(72, 3, 0, len(scatter)), second),
    ]
    if shape == "stock":

        def refresh(indices, changes):
            updated = batch.replaced(indices, codec.prepare(changes))
            return updated.pages(range(count)).snapshot(73, 4, 0, count)

        last = dict(source[-1], on_hand=source[-1]["on_hand"] + 7)
        all_rows = [dict(row, on_hand=row["on_hand"] + 7) for row in source]
        tasks += [
            (
                "refresh_one",
                lambda: refresh((count - 1,), [last]),
                codec.snapshot(73, 4, [*source[:-1], last]),
            ),
            (
                "refresh_all",
                lambda: refresh(range(count), all_rows),
                codec.snapshot(73, 4, all_rows),
            ),
        ]

    def verify(task, result, expected):
        if task == "decode":
            assert result == source
        elif task == "validate":
            assert result == count
        elif task in ("prepare", "capture"):
            fresh, order, selection = result
            assert order.frame(0, count) == frame
            assert selection.snapshot(72, 3, 0, len(scatter)) == second
            return fresh.allocated_bytes
        else:
            assert result == expected, (task, route, shape, count)
        return 0

    for task, action, payload in tasks:
        # Get the payload identity outside every timed interval.
        fingerprint = int.from_bytes(hashlib.sha256(payload).digest()[:8], "big")
        yield (count, shape + "." + task, route), action, payload, fingerprint, verify
    assert full.frame(0, count) == frame


def main(plan, run):
    shuffle = random.Random(0x70251 ^ run).shuffle
    workloads = [
        case
        for data in json.loads(Path("fixture.json").read_bytes())
        for route in plan["routes"]
        if not route.startswith("js-")
        for case in cases(route, **data)
    ]
    for sample in range(-plan["warmups"], plan["samples"]):
        shuffle(workloads)
        for labels, action, payload, fingerprint, verify in workloads:
            start = perf_counter_ns()
            result = action()
            ns = perf_counter_ns() - start
            retained = verify(labels[1].split(".")[1], result, payload)
            del result
            if sample >= 0:
                print(
                    run,
                    *labels,
                    sample,
                    len(payload),
                    fingerprint,
                    retained,
                    ns,
                    sep=",",
                )


if __name__ == "__main__":
    if not __debug__:
        raise ValueError("run with assertions enabled")
    plan = json.loads(Path("plan.json").read_bytes())
    if sys.argv[1] == "fixture":
        fixture(plan)
    else:
        main(plan, int(sys.argv[1]))
