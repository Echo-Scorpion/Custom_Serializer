"""Timed receipt, application approval and publication on synthetic stock."""

import hashlib
import json
import random
import sys
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from time import perf_counter_ns

from custom_serializer import Checkpoint, Layout
from json_rows import validate_rows
from producer import generated, records
from refresh_controls import Reference, codecs
from writer_checks import validate_refresh

BASE = 7


def totals(rows):
    # Independent targets. All integers in this fixture stay exact in Node.
    return (
        sum(r["on_hand"] for r in rows),
        sum(r["allocated"] for r in rows),
        sum(r["incoming"] for r in rows),
        sum(r["on_hand"] * r["unit_cents"] for r in rows),
        sum(r["active"] for r in rows),
        sum(r["counted_day"] is None for r in rows),
        sum("note" not in r for r in rows),
        sum(r.get("note", False) is None for r in rows),
    )


def add(a, row, sign):
    a[0] += sign * row["on_hand"]
    a[1] += sign * row["allocated"]
    a[2] += sign * row["incoming"]
    a[3] += sign * row["on_hand"] * row["unit_cents"]
    a[4] += sign * row["active"]
    a[5] += sign * (row["counted_day"] is None)
    a[6] += sign * ("note" not in row)
    a[7] += sign * (row.get("note", False) is None)


def changed(row):
    out = dict(row, on_hand=row["on_hand"] + 7, active=not row["active"])
    if "note" not in row:
        out["note"] = None
    elif row["note"] is None:
        out["note"] = "Counted"
    else:
        del out["note"]
    return out


class Approval:
    def __init__(self, stream, rows):
        self.scope = (stream, 1, "reader")
        self.active = self.scope
        self.keys = tuple(r["sku"] for r in rows)
        self.start = totals(rows)

    def initial(self):
        return self.check(BASE, self.start)

    def check(self, version, goal, *, adjust=False):
        scope, keys, start = self.scope, self.keys, self.start

        def verify(previous, page, indices):
            if (
                self.active != scope
                or page.stream != scope[0]
                or len(page) != len(keys)
                or page.revision != version
            ):
                return False
            if previous is not None and indices is not None and adjust:
                result = list(start)
                for i in indices:
                    row = page.copy_rows(i, i + 1)[0]
                    if row["sku"] != keys[i]:
                        return False
                    add(result, previous.copy_rows(i, i + 1)[0], -1)
                    add(result, row, 1)
            else:
                result = [0] * 8
                for i, row in enumerate(page.copy_rows()):
                    if row["sku"] != keys[i]:
                        return False
                    add(result, row, 1)
            return tuple(result) == goal and self.active == scope

        return verify


def refresh_adapter(receiver, stream, n):
    checked = receiver["checked"]
    sparse = receiver["sparse"]
    backend, fmt = receiver["backend"], receiver["format"]
    if fmt in ("general", "compact"):
        codec = generated.with_backend("native" if backend == "native" else "portable")
        layout = Layout.GENERAL if fmt == "general" else Layout.COMPACT

        def new():
            approve = codec.receiver(stream, sparse=sparse).accept_checked
            return lambda message, verify, delta: approve(message, verify)

        def encode(revision, rows, edits):
            if edits is None:
                return codec.snapshot(stream, revision, rows, layout)
            return codec.changes(Checkpoint(stream, BASE, n), revision, edits)

        return new, encode

    dumps, decode = codecs(fmt)

    def encode(revision, rows, edits):
        if checked:
            validate_refresh(stream, BASE, n, revision, rows, edits)
        if edits is None:
            return dumps(dict(stream=stream, revision=revision, rows=rows))
        return dumps(
            dict(stream=stream, base=BASE, revision=revision, count=n, changes=edits)
        )

    return lambda: Reference(stream, decode, sparse=sparse).accept, encode


def identify(data):
    return len(data), int.from_bytes(hashlib.sha256(data).digest()[:8], "big")


def preflight(new, encode, stream, rows):
    approval = Approval(stream, rows)
    start = encode(BASE, rows, None)
    final = [changed(rows[0]), *rows[1:]]
    goal = totals(final)
    initial = approval.initial()

    def delta(first):
        return encode(BASE + 1, final, [(0, first)])

    for adjust in (False, True):
        verify = approval.check(BASE + 1, goal, adjust=adjust)
        accept = new()
        old = accept(start, initial, False)
        wrong = dict(final[0], sku="other")
        assert totals([wrong, *rows[1:]]) == goal
        message = delta(final[0])
        for data, approved, allowed in (
            (delta(wrong), verify, True),
            (delta(rows[0]), verify, True),
            (message, verify, False),
            (start, initial, False),
            (message[:-1], verify, True),
        ):
            approval.active = approval.scope if allowed else (stream, 2, "revoked")
            try:
                accept(data, approved, data != start)
            except ValueError:
                pass
            else:
                raise AssertionError("bad approval")
            approval.active = approval.scope
            assert accept(start, initial, False) is old
        assert accept(message, verify, True).copy_rows() == final
        assert old.copy_rows() == rows


def check_limits(row):
    # Avoid allocating or decoding a giant packet just to exercise the receiver gate.
    # The message has one more row than the 13-field cell limit permits.
    def decode(data, delta):
        return dict(stream=1, revision=1, rows=[row] * 76924)

    def unreachable(*args):
        raise AssertionError("oversized page reached the callback")

    try:
        Reference(1, decode).accept(b"fixture", unreachable, False)
    except ValueError:
        return
    raise AssertionError("accepted oversized page")


def check_writer(encode, rows):
    row = rows[0]
    for edits in (
        [(0, dict(row, active=1))],
        [(0, dict(row, on_hand=1.0))],
        [(0, row), (0, row)],
        [(1, row), (0, row)],
        [(len(rows), row)],
    ):
        try:
            encode(BASE + 1, rows, edits)
        except (ValueError, TypeError):
            continue
        raise AssertionError("accepted malformed edits")


def verify_page(page, stream, revision, copied, expected):
    assert type(page.stream) is int and page.stream == stream
    assert type(page.revision) is int and page.revision == revision
    # Equality alone accepts a float or bool where an int was expected.
    assert validate_rows("stock", copied) == expected


@dataclass(slots=True, kw_only=True)
class Trial:
    labels: tuple
    info: tuple
    new: Callable
    encode: Callable
    initial: Callable
    verify: Callable
    seed: bytes
    expected: bytes
    target: list
    edits: list | None
    original: list
    updated: list
    stream: int
    revision: int

    def run(self):
        # Begin with a newly verified page. Check both generations outside timing.
        begin = perf_counter_ns()
        accept = self.new()
        old = accept(self.seed, self.initial, False)
        ready = perf_counter_ns()
        message = self.encode(self.revision, self.target, self.edits)
        sent = perf_counter_ns()
        result = accept(message, self.verify, self.edits is not None)
        done = perf_counter_ns()
        copied = result.copy_rows()
        copied_at = perf_counter_ns()
        assert message == self.expected and message is not self.seed
        verify_page(old, self.stream, BASE, old.copy_rows(), self.original)
        verify_page(result, self.stream, self.revision, copied, self.updated)
        copied[-1].clear()
        i = len(self.updated) - 1
        assert result.copy_rows(i, i + 1) == self.updated[i:]
        assert (result is old) == (self.revision == BASE)
        return ready - begin, sent - ready, done - sent, copied_at - done


def jobs(plan):
    source = json.loads(Path("refresh-rows.json").read_bytes())
    check_limits(source[0])
    for n, event, count in plan["scenarios"]:
        rows = source[:n]
        stream = 10000 + n
        approval = Approval(stream, rows)
        target = list(rows)
        edits = []
        for j in range(1, count + 1):
            i = j * n // count - 1
            target[i] = changed(rows[i])
            edits.append((i, target[i]))
        delta = event not in ("repeat", "replace")
        revision = BASE + int(event != "repeat")
        original = list(map(dict.copy, rows))
        updated = list(map(dict.copy, target))
        goal = totals(updated)
        initial = approval.initial()
        for route, receiver in plan["python_receivers"].items():
            if n < receiver["min_rows"]:
                continue
            new, encode = refresh_adapter(receiver, stream, n)
            if n == (200 if receiver["sparse"] else 16) and event == "one":
                preflight(new, encode, stream, rows)
                if receiver["checked"]:
                    check_writer(encode, rows)
            seed = encode(BASE, rows, None)
            changes = edits if delta else None
            expected = encode(revision, target, changes)
            assert (expected == seed) == (event == "repeat")
            for policy in ("scan", "adjust"):
                yield Trial(
                    labels=(n, event + "." + policy, route),
                    info=(*identify(seed), *identify(expected)),
                    new=new,
                    encode=encode,
                    seed=seed,
                    expected=expected,
                    initial=initial,
                    verify=approval.check(revision, goal, adjust=policy == "adjust"),
                    stream=stream,
                    revision=revision,
                    target=target,
                    edits=changes,
                    original=original,
                    updated=updated,
                )


def main(plan, run):
    work = list(jobs(plan))
    shuffle = random.Random(0x1746 ^ run).shuffle
    for sample in range(-plan["warmups"], plan["samples"]):
        shuffle(work)
        for trial in work:
            durations = trial.run()
            if sample >= 0:
                print(run, *trial.labels, sample, *trial.info, *durations, sep=",")


if __name__ == "__main__":
    if not __debug__:
        raise ValueError("run with assertions enabled")
    plan = json.loads(Path("plan.json").read_bytes())
    if sys.argv[1] == "fixture":
        n = max(n for n, _, _ in plan["scenarios"])
        Path("refresh-rows.json").write_bytes(json.dumps(records(n)).encode("ascii"))
    else:
        main(plan, int(sys.argv[1]))
