/** Compare equally checked synthetic revisions. No external packets are accepted. */
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { serialize, deserialize } from "node:v8";
import { Layout } from "custom-serializer-reference";
import { codec } from "./stock.ts";
import { validateRow } from "./json.mjs";
import { validateRefresh } from "./writer_checks.mjs";
import { shuffler } from "./sampling.mjs";

const BASE = 7;
const noChanges = Object.freeze([]);
const decoder = new TextDecoder("utf-8", { fatal: true });
const loadJson = (data) => JSON.parse(decoder.decode(data));
const saveJson = (data) => Buffer.from(JSON.stringify(data));

function requireValid(ok) {
  if (!ok) throw new RangeError("invalid refresh");
}

// The control can use the expected operation to pick its decoder.
function reference(stream, decode) {
  let busy = false,
    prior,
    packet;
  return (bytes, verify, delta) => {
    requireValid(!busy && Buffer.isBuffer(bytes) && bytes.length <= 64 << 20);
    busy = true;
    try {
      if (!delta && packet && packet.equals(bytes)) {
        requireValid(verify(prior, prior, noChanges) === true);
        return prior;
      }
      const msg = decode(bytes);
      requireValid(
        msg &&
          msg.stream === stream &&
          Number.isSafeInteger(msg.revision) &&
          msg.revision >= 0 &&
          (!prior || msg.revision > prior.revision),
      );
      let rows,
        indices = null;
      if (delta) {
        requireValid(
          prior &&
            Object.keys(msg).length === 5 &&
            msg.base === prior.revision &&
            msg.count === prior.rows.length &&
            Array.isArray(msg.changes) &&
            msg.changes.length <= msg.count,
        );
        // Give every reader the same frozen-row reuse opportunities.
        const n = msg.changes.length;
        rows =
          n === 0
            ? prior.rows
            : n === msg.count
              ? new Array(n)
              : [...prior.rows];
        indices = n ? new Array(n) : noChanges;
        let prev = -1;
        for (let j = 0; j < n; j++) {
          const pair = msg.changes[j];
          requireValid(Array.isArray(pair) && pair.length === 2);
          const [i, row] = pair;
          requireValid(Number.isInteger(i) && i > prev && i < msg.count);
          validateRow(row);
          rows[i] = Object.freeze(row);
          prev = i;
          indices[j] = i;
        }
        if (n) Object.freeze(indices);
      } else {
        rows = msg.rows;
        requireValid(
          Object.keys(msg).length === 3 &&
            Array.isArray(rows) &&
            rows.length <= 100000 &&
            rows.length * 13 <= 1000000 &&
            (!prior || rows.length === prior.rows.length),
        );
        for (const row of rows) {
          validateRow(row);
          Object.freeze(row);
        }
      }
      const page = Object.freeze({
        stream,
        revision: msg.revision,
        rows: Object.freeze(rows),
      });
      const retained = delta ? undefined : Buffer.from(bytes);
      requireValid(verify(prior, page, indices) === true);
      prior = page;
      packet = retained;
      return page;
    } finally {
      busy = false;
    }
  };
}

function changed(row) {
  const out = { ...row, on_hand: row.on_hand + 7, active: !row.active };
  if (!Object.hasOwn(row, "note")) out.note = null;
  else if (row.note === null) out.note = "Counted";
  else delete out.note;
  return out;
}

function totals(rows) {
  const sum = (pick) => rows.reduce((a, row) => a + pick(row), 0);
  return [
    sum((r) => r.on_hand),
    sum((r) => r.allocated),
    sum((r) => r.incoming),
    sum((r) => r.on_hand * r.unit_cents),
    sum((r) => r.active),
    sum((r) => r.counted_day === null),
    sum((r) => !Object.hasOwn(r, "note")),
    sum((r) => r.note === null),
  ];
}

function add(a, r, sign) {
  a[0] += sign * r.on_hand;
  a[1] += sign * r.allocated;
  a[2] += sign * r.incoming;
  a[3] += sign * r.on_hand * r.unit_cents;
  a[4] += sign * r.active;
  a[5] += sign * (r.counted_day === null);
  a[6] += sign * !Object.hasOwn(r, "note");
  a[7] += sign * (r.note === null);
}

function approvalFor(stream, rows) {
  const scope = Object.freeze({ stream, generation: 1, role: "reader" });
  return {
    scope,
    active: { current: scope },
    keys: rows.map((r) => r.sku),
    start: totals(rows),
  };
}

function check({ scope, active, keys, start }, revision, goal, adjust = false) {
  return (prior, page, indices) => {
    if (
      active.current !== scope ||
      page.stream !== scope.stream ||
      page.revision !== revision ||
      page.rows.length !== keys.length
    )
      return false;
    let result;
    if (adjust && prior && indices !== null) {
      result = start.slice();
      for (const i of indices) {
        const row = page.rows[i];
        if (row.sku !== keys[i]) return false;
        add(result, prior.rows[i], -1);
        add(result, row, 1);
      }
    } else {
      result = [0, 0, 0, 0, 0, 0, 0, 0];
      for (let i = 0; i < page.rows.length; i++) {
        const row = page.rows[i];
        if (row.sku !== keys[i]) return false;
        add(result, row, 1);
      }
    }
    return (
      goal.every((value, i) => value === result[i]) && active.current === scope
    );
  };
}

function refreshAdapter(route, n) {
  const checked = route.endsWith(".checked");
  if (checked) route = route.slice(0, -8);
  const id = 10000 + n;
  if (route === "js-json" || route === "js-v8") {
    const [save, load] =
      route === "js-json" ? [saveJson, loadJson] : [serialize, deserialize];
    return {
      stream: id,
      base: BASE,
      next: BASE + 1,
      create: () => reference(id, load),
      encode(revision, rows, changes) {
        if (checked) validateRefresh(id, BASE, n, revision, rows, changes);
        return save(
          changes === null
            ? { stream: id, revision, rows }
            : { stream: id, base: BASE, revision, count: n, changes },
        );
      },
    };
  }
  assert(route === "js-general" || route === "js-compact");
  const stream = BigInt(id),
    base = BigInt(BASE);
  const layout = route === "js-general" ? Layout.General : Layout.Compact;
  return {
    stream,
    base,
    next: base + 1n,
    create: () => codec.receiver(stream).acceptChecked,
    encode: (revision, rows, changes) =>
      changes === null
        ? codec.snapshot(stream, revision, rows, layout)
        : codec.changes(
            { stream, revision: base, count: n },
            revision,
            changes,
          ),
  };
}

function identify(data) {
  return [
    data.length,
    createHash("sha256").update(data).digest().readBigUInt64BE(0),
  ];
}

function checkLimits(row) {
  const decode = () => ({
    stream: 1,
    revision: 1,
    rows: Array(76924).fill(row),
  });
  const accept = reference(1, decode);
  assert.throws(
    () =>
      accept(
        Buffer.from("fixture"),
        () => assert.fail("oversized page reached the callback"),
        false,
      ),
    RangeError,
  );
}

function checkWriter({ encode, next }, rows) {
  const first = rows[0];
  // Keep malformed numbers off the measured objects' shared V8 shapes.
  // A fractional test value can otherwise change repeat packets to doubles.
  const malformed = (patch) => Object.assign(Object.create(null), first, patch);
  for (const edits of [
    [[0, malformed({ active: 1 })]],
    [[0, malformed({ on_hand: 1.25 })]],
    [
      [0, first],
      [0, first],
    ],
    [
      [1, first],
      [0, first],
    ],
    [[rows.length, first]],
  ])
    assert.throws(() => encode(next, rows, edits), RangeError);
}

function preflight(api, rows, context) {
  const { stream, base, next, create, encode } = api;
  const { scope, active } = context;
  const start = encode(base, rows, null);
  const target = rows.slice();
  target[0] = changed(rows[0]);
  const goal = totals(target);
  const initial = check(context, base, context.start);
  const delta = (row) => encode(next, target, [[0, row]]);
  for (const adjust of [false, true]) {
    const verify = check(context, next, goal, adjust);
    const accept = create();
    const old = accept(start, initial, false);
    const wrong = { ...target[0], sku: "other" };
    assert.deepEqual(totals([wrong, ...rows.slice(1)]), goal);
    const message = delta(target[0]);
    for (const [data, approved, allowed] of [
      [delta(wrong), verify, true],
      [delta(rows[0]), verify, true],
      [message, verify, false],
      [start, initial, false],
      [message.subarray(0, message.length - 1), verify, true],
    ]) {
      active.current = allowed
        ? scope
        : { stream, generation: 2, role: "revoked" };
      assert.throws(() => accept(data, approved, data !== start));
      active.current = scope;
      assert.equal(accept(start, initial, false), old);
    }
    assert.deepEqual(accept(message, verify, true).rows, target);
    assert.deepEqual(old.rows, rows);
  }
}

const { scenarios, routes, warmups, samples } = JSON.parse(
  readFileSync("plan.json", "utf8"),
);
const fixture = JSON.parse(readFileSync("refresh-rows.json", "utf8"));
checkLimits(fixture[0]);
const run = Number(process.argv[4]);
const shuffle = shuffler(run);
const work = [];
for (const [n, event, count] of scenarios) {
  const rows = fixture.slice(0, n);
  const target = rows.slice();
  const edits = [];
  for (let j = 1; j <= count; j++) {
    const i = Math.floor((j * n) / count) - 1;
    target[i] = changed(rows[i]);
    edits.push([i, target[i]]);
  }
  const changes = event === "repeat" || event === "replace" ? null : edits;
  const original = structuredClone(rows),
    updated = structuredClone(target);
  const goal = totals(updated);
  for (const route of routes.filter((c) => c.startsWith("js-"))) {
    const api = refreshAdapter(route, n);
    const { stream, base, next, create, encode } = api;
    const context = approvalFor(stream, rows);
    const version = event === "repeat" ? base : next;
    const initial = check(context, base, context.start);
    if (n === 16 && event === "one") {
      preflight(api, rows, context);
      if (route.endsWith(".checked")) checkWriter(api, rows);
    }
    const seed = encode(base, rows, null);
    const expected = encode(version, target, changes);
    assert.equal(Buffer.compare(seed, expected) === 0, event === "repeat");
    for (const policy of ["scan", "adjust"]) {
      const verify = check(context, version, goal, policy === "adjust");
      work.push({
        labels: [n, event + "." + policy, route],
        info: [...identify(seed), ...identify(expected)],
        create,
        stream,
        base,
        original,
        updated,
        seed,
        initial,
        encode,
        version,
        target,
        changes,
        expected,
        verify,
      });
    }
  }
}
const now = process.hrtime.bigint;
const output = [];
for (let sample = -warmups; sample < samples; sample++) {
  shuffle(work);
  for (const {
    labels,
    info,
    create,
    stream,
    base,
    original,
    updated,
    seed,
    initial,
    encode,
    version,
    target,
    changes,
    expected,
    verify,
  } of work) {
    const begin = now();
    const accept = create();
    const old = accept(seed, initial, false);
    const ready = now();
    const message = encode(version, target, changes);
    const sent = now();
    const result = accept(message, verify, changes !== null);
    const done = now();
    // The stock fixture has only scalar cells. Copy after publication.
    const copied = result.rows.map((row) => ({ ...row }));
    const copiedAt = now();
    assert.notEqual(seed, message);
    assert.equal(Buffer.compare(message, expected), 0);
    assert.equal(old.stream, stream);
    assert.equal(old.revision, base);
    assert.deepEqual(old.rows, original);
    assert.equal(result.stream, stream);
    assert.equal(result.revision, version);
    assert.deepEqual(result.rows, updated);
    assert.deepEqual(copied, updated);
    copied.at(-1).sku = "detached";
    assert.equal(result.rows.at(-1).sku, updated.at(-1).sku);
    assert.equal(result === old, version === base);
    if (sample >= 0)
      output.push(
        [
          run,
          ...labels,
          sample,
          ...info,
          ready - begin,
          sent - ready,
          done - sent,
          copiedAt - done,
        ].join(","),
      );
  }
}
process.stdout.write(output.join("\n") + "\n");
