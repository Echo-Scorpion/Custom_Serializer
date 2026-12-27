import assert from "node:assert/strict";
import { encode, Layout, Kind, Mode, NamedCodec } from "./index.ts";

const schema = {
  id: 9,
  version: 2,
  fields: [
    { id: 2, kind: Kind.Text, maxLen: 8 },
    { id: 4, kind: Kind.I64, tag: 2 },
    { id: 8, kind: Kind.Bool, mode: Mode.Nullable },
    { id: 22, kind: Kind.Bytes, mode: Mode.Optional, maxLen: 4 },
  ],
};
const template = encode(schema, []);
const names = ["sku", "stock", "ready", "raw"];
const records = [
  { sku: "000-Ø", stock: -(2n ** 63n), ready: null },
  { stock: 2n ** 63n - 1n, sku: "二", ready: false, raw: null },
  { sku: "", stock: 0n, ready: true, raw: new Uint8Array([0, 255]) },
];
const numeric = [
  { 2: "000-Ø", 4: -(2n ** 63n), 8: null },
  { 2: "二", 4: 2n ** 63n - 1n, 8: false, 22: null },
  { 2: "", 4: 0n, 8: true, 22: new Uint8Array([0, 255]) },
];
const codec = new NamedCodec(template, names);
for (const layout of Object.values(Layout)) {
  const expected = encode(schema, numeric, layout);
  assert.deepEqual(codec.encode(records, layout), expected);
  assert.deepEqual(codec.decode(expected), records);
}
console.log("Named records match ID records in every layout");

for (const key of [
  "",
  1,
  "ready",
  "__proto__",
  "constructor",
  "prototype",
  "key\nx",
  "\ud800",
]) {
  assert.throws(
    () => new NamedCodec(template, [key, ...names.slice(1)]),
    RangeError,
  );
}
assert.throws(() => new NamedCodec(template, "abcd"), RangeError);
const badKeys = [...names];
const stable = new NamedCodec(template, badKeys);
badKeys[0] = "sku2";
assert.deepEqual(stable.decode(stable.encode(records)), records);
for (const patch of [
  { ready: undefined },
  { raw: undefined },
  { stock: 123 },
  { ready: 0 },
  { sku: "Ø".repeat(5) },
  { stock: 2n ** 63n },
  { raw: [1] },
  { typo: 0 },
  { [Symbol("value")]: 1 },
])
  assert.throws(() => codec.encode([{ ...records[0], ...patch }]), RangeError);
const inherited = Object.create({ ready: true });
Object.assign(inherited, { sku: "a", stock: 1n });
assert.throws(() => codec.encode([inherited]), RangeError);
console.log("Rejected unsafe names, lossy values, hidden and inherited fields");

const stream = 2n ** 64n - 1n;
const firstBytes = codec.snapshot(stream, 7n, records, Layout.Compact);
const first = codec.open(stream, firstBytes);
assert.deepEqual(first.checkpoint, { stream, revision: 7n, count: 3 });
assert.deepEqual(first.rows, records);
const patch = codec.changes(first.checkpoint, 8n, [[0, records[2]]]);
const second = first.refresh(patch);
assert.equal(second.revision, 8n);
assert.equal(first.rows[1], second.rows[1]);
assert.deepEqual(second.rows[0], records[2]);
assert.deepEqual(first.rows, records);
const { SnapshotMismatch } = await import("./index.ts");
assert.throws(() => second.refresh(patch), SnapshotMismatch);
assert.throws(() => codec.open(2n, firstBytes), SnapshotMismatch);
assert.throws(
  () => first.refresh(codec.changes(second.checkpoint, 9n, [])),
  SnapshotMismatch,
);
const full = codec.snapshot(stream, 9n, second.rows);
const recovered = first.refresh(full);
assert.deepEqual(recovered.rows, second.rows);
assert.equal(recovered.revision, 9n);
assert.throws(
  () => second.refresh(codec.snapshot(stream, 9n, records.slice(0, 1))),
  SnapshotMismatch,
);
for (const bytes of [full, patch]) {
  for (let i = 0; i < bytes.length; i++)
    assert.throws(() => first.refresh(bytes.subarray(0, i)));
}
for (const indices of [[-1], [3], [1, 1], [2, 0], [true], [0.1]]) {
  assert.throws(
    () =>
      codec.changes(
        first.checkpoint,
        8n,
        indices.map((i) => [i, records[0]]),
      ),
    RangeError,
  );
}
for (const invalid of [-1n, 2n ** 64n, 7, undefined])
  assert.throws(() => codec.snapshot(invalid, 8n, records), RangeError);
assert.equal(first.revision, 7n);
assert.deepEqual(first.rows, records);
console.log("Exact-base updates, recovery, limits and all truncations passed");
