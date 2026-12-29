"""Measure additional traced Python memory while keeping 64 approved revisions."""

import argparse
import gc
import hashlib
import json
import platform
import sys
import tracemalloc
from pathlib import Path

STEPS = 64
STREAM = 701
START = 2**53


def changed(i, step):
    return dict(id=i, stock=323, comment=step.to_bytes(4, "little"))


def measure(cs, count, backend, sparse):
    template = cs.encode(
        cs.Schema(
            107,
            1,
            (
                cs.Field(1, cs.Kind.U32),
                cs.Field(2, cs.Kind.I64),
                cs.Field(3, cs.Kind.BYTES, cs.Mode.OPTIONAL, 4),
            ),
        ),
        [],
    )
    codec = cs.NamedCodec(template, ("id", "stock", "comment"), backend=backend)
    receiver = codec.receiver(STREAM, sparse=sparse)
    rows = [dict(id=i, stock=316) for i in range(count)]
    seed = codec.snapshot(STREAM, START, rows, cs.Layout.COMPACT)
    positions = [step * 173 % count for step in range(STEPS)]
    if len(set(positions)) != STEPS:
        raise ValueError("need distinct changes")
    messages = [
        codec.changes(
            cs.Checkpoint(STREAM, START + step, count),
            START + step + 1,
            [(i, changed(i, step))],
        )
        for step, i in enumerate(positions)
    ]
    history = [None] * (STEPS + 1)

    def verify(old, new, indices):
        step = old.revision - START
        i = positions[step]
        return (
            indices == (i,)
            and old.copy_rows(i, i + 1) == [rows[i]]
            and new.revision == old.revision + 1
            and new.copy_rows(i, i + 1) == [changed(i, step)]
        )

    # The initial message, edits and list of result slots already exist.
    if tracemalloc.is_tracing():
        raise ValueError("start a fresh process without allocation tracing")
    gc.collect()
    tracemalloc.start(1)
    try:
        history[0] = receiver.accept(seed)
        gc.collect()
        initial = tracemalloc.get_traced_memory()[0]
        for k, message in enumerate(messages):
            history[k + 1] = receiver.accept_checked(message, verify)
        gc.collect()
        retained = tracemalloc.get_traced_memory()[0] - initial
    finally:
        tracemalloc.stop()

    # Re-read every row of every saved revision after the measurement.
    for k, page in enumerate(history):
        if k:
            i = positions[k - 1]
            rows[i] = changed(i, k - 1)
        if (
            page.checkpoint != cs.Checkpoint(STREAM, START + k, count)
            or page.copy_rows() != rows
        ):
            raise ValueError("unexpected retained page")
    return dict(
        python=platform.python_version(),
        backend=codec.backend,
        sparse=sparse,
        rows=count,
        changes=STEPS,
        initial_bytes=initial,
        history_bytes=retained,
        packets_sha256=hashlib.sha256(seed + b"".join(messages)).hexdigest(),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--rows", type=int, choices=(128, 500, 2048, 8192), default=8192
    )
    parser.add_argument(
        "--sparse", action="store_true", help="Share groups of unchanged rows"
    )
    parser.add_argument(
        "--native",
        action="store_true",
        help="Require a matching installed native extension",
    )
    args = parser.parse_args()
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "bindings/python"))
    try:
        import custom_serializer as cs
    finally:
        sys.path.pop(0)
    backend = "native" if args.native else "portable"
    print(json.dumps(measure(cs, args.rows, backend, args.sparse)))


if __name__ == "__main__":
    main()
