import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Kind } from "custom-serializer-reference";
import { codec } from "./entry.ts";
import { codec as line } from "./line.ts";

// No optional properties. The generated literal must keep every required key
// and consume nullable fields in wire order, including an explicit null.
const lines = [
  { "part.no": "0004-Ø", cost: null, posted: true, serial: (1n << 64n) - 1n },
  { "part.no": "板/2", cost: -0, posted: false, serial: 0n },
];
for (const layout of [1, 2, 3, 4]) {
  const encoded = line.snapshot(2n, 8n, lines, layout);
  const decoded = line.open(2n, encoded);
  assert.deepEqual(decoded.rows, lines);
  assert.deepEqual(Object.keys(decoded.rows[0]), Object.keys(lines[0]));
  const update = line.changes(decoded.checkpoint, 9n, [[0, lines[1]]]);
  assert.deepEqual(decoded.refresh(update).rows, [lines[1], lines[1]]);
  assert.throws(() => line.open(2n, encoded.subarray(0, -1)));
}

const frames = Object.fromEntries(
  readFileSync("v1.txt", "ascii")
    .trim()
    .split(/\r?\n/)
    .map((line) => {
      const [key, data] = line.split(" ");
      return [key, new Uint8Array(Buffer.from(data, "hex"))];
    }),
);
assert.deepEqual(codec.encode([]), frames.Template);
const original = codec.decode(frames.General);
const columns = new Uint8Array(readFileSync("columns.bin"));
assert.deepEqual(columns, frames.Columnar);
assert.deepEqual(codec.decode(columns), original);
// Construct the same columns from literal application values. This does
// not depend on any of the row codecs or on the host byte order.
function packed(width, method, ...cells) {
  const bytes = new Uint8Array(width * cells.length);
  const view = new DataView(bytes.buffer);
  cells.forEach((value, i) => view[method](i * width, value, true));
  return bytes;
}
const ends = (...words) => packed(4, "setUint32", ...words);
const encoder = new TextEncoder();
const inputs = [
  {
    fieldId: 1,
    kind: Kind.Text,
    values: encoder.encode("0001-Ø\ufeff中\0💡"),
    offsets: ends(0, 7, 18, 18),
  },
  {
    fieldId: 2,
    kind: Kind.I64,
    values: packed(8, "setBigInt64", -(2n ** 63n), 2n ** 63n - 1n, -1n),
  },
  {
    fieldId: 3,
    kind: Kind.U64,
    values: packed(8, "setBigUint64", 2n ** 64n - 1n, 0n, 128n),
  },
  {
    fieldId: 4,
    kind: Kind.F64,
    values: packed(8, "setFloat64", -0, 0.125, 123.5),
  },
  {
    fieldId: 6,
    kind: Kind.Text,
    values: encoder.encode("01.2300"),
    offsets: ends(0, 7),
    tags: Uint8Array.of(0, 1, 2),
  },
  {
    fieldId: 7,
    kind: Kind.Bool,
    values: Uint8Array.of(0, 1),
    tags: Uint8Array.of(2, 1, 2),
  },
  {
    fieldId: 8,
    kind: Kind.Bytes,
    values: Uint8Array.of(0, 255, 3, 1, 2, 3, 4, 5),
    offsets: ends(0, 3, 3, 8),
  },
  {
    fieldId: 9,
    kind: Kind.F32,
    values: packed(4, "setFloat32", -1.25, 0, 3.25),
  },
  { fieldId: 10, kind: Kind.U8, values: Uint8Array.of(255, 0, 1) },
  {
    fieldId: 11,
    kind: Kind.U16,
    values: packed(2, "setUint16", 65535, 256, 42),
  },
  {
    fieldId: 12,
    kind: Kind.U32,
    values: packed(4, "setUint32", 2 ** 32 - 1, 127, 128),
  },
  { fieldId: 13, kind: Kind.I8, values: packed(1, "setInt8", -128, 127, 0) },
  {
    fieldId: 14,
    kind: Kind.I16,
    values: packed(2, "setInt16", -32768, 324, 0),
  },
  {
    fieldId: 15,
    kind: Kind.I32,
    values: packed(4, "setInt32", -(2 ** 31), -8910, 0),
  },
];
assert.deepEqual(codec.encodeColumns(3, inputs), columns);
assert.equal(codec.validateFrame(frames.General), original.length);
assert.equal(original[0].code, "0001-Ø");
assert.equal(original[0].price, 2n ** 64n - 1n);
assert.equal("note" in original[0], false);
assert.equal(original[1].note, null);
assert.equal(original[2].note, "01.2300");
assert.deepEqual(original[0].bytes, Uint8Array.of(0, 255, 3));
function packet(frame) {
  const bytes = new Uint8Array(20 + frame.length);
  bytes.set([67, 83, 83, 49]);
  const data = new DataView(bytes.buffer);
  data.setBigUint64(4, 915n, true);
  data.setBigUint64(12, 17n, true);
  bytes.set(frame, 20);
  return bytes;
}
const layouts = ["General", "Fixed", "Columnar", "Compact"];
for (const [i, name] of layouts.entries()) {
  assert.deepEqual(codec.encode(original, i + 1), frames[name]);
  assert.deepEqual(
    codec.snapshot(915n, 17n, original, i + 1),
    packet(frames[name]),
  );
  assert.deepEqual(codec.open(915n, packet(frames[name])).rows, original);
}
const first = codec.open(915n, packet(frames.General));
const selected = codec.open(916n, new Uint8Array(readFileSync("prepared.bin")));
assert.equal(selected.revision, 2n ** 64n - 1n);
assert.deepEqual(selected.rows, [original[2], original[0], original[2]]);
const compact = new Uint8Array(readFileSync("prepared-compact.bin"));
assert.deepEqual(
  compact,
  codec.snapshot(916n, selected.revision, selected.rows, 4),
);
assert.deepEqual(codec.open(916n, compact).rows, selected.rows);
assert.equal(codec.validateFrame(frames.Compact, 4), original.length);
for (const batch of [
  codec.prepare(original, 4),
  codec.prepareFrame(frames.Compact, 4),
]) {
  assert.deepEqual(batch.snapshot(916n, selected.revision, [2, 0, 2]), compact);
  assert.deepEqual(batch.pages().frame(0, original.length), frames.Compact);
  assert.throws(() => batch.changes(first.checkpoint, 18n, [1]));
}
const replacement = { ...original[1], note: "Revised" };
const prepared = codec.prepare(original);
assert.deepEqual(
  codec.prepareFrame(frames.General).snapshot(916n, 2n ** 64n - 1n, [2, 0, 2]),
  new Uint8Array(readFileSync("prepared.bin")),
);
const pages = prepared.pages([2, 0, 2]);
const exact = new Uint8Array(pages.snapshotByteLength(0, 3));
assert.deepEqual(
  pages.snapshotInto(exact, 916n, 2n ** 64n - 1n, 0, 3),
  new Uint8Array(readFileSync("prepared.bin")),
);
assert.deepEqual(
  prepared.pages().frameInto(new Uint8Array(frames.General.length), 0, 3),
  frames.General,
);
assert.deepEqual(prepared.pages().frame(0, 3), frames.General);
assert.deepEqual(
  prepared.snapshot(916n, 2n ** 64n - 1n, [2, 0, 2]),
  new Uint8Array(readFileSync("prepared.bin")),
);
const patch = codec.prepare([replacement]);
assert.deepEqual(patch.changes(first.checkpoint, 19n, [1], [0]), frames.Delta);
assert.deepEqual(
  prepared.replaced([1], patch).changes(first.checkpoint, 19n, [1]),
  frames.Delta,
);
const revised = first.refresh(new Uint8Array(readFileSync("revised.bin")));
assert.deepEqual(revised.rows, [original[0], replacement, original[2]]);
assert.equal(revised.revision, 19n);
const receiver = codec.receiver(915n);
const received = receiver.accept(packet(frames.General));
assert.equal(receiver.accept(packet(frames.General)), received);
assert.deepEqual(receiver.accept(frames.Delta).rows, revised.rows);
assert.throws(() => receiver.accept(packet(frames.General)));
const checked = codec.receiver(915n);
const initial = checked.acceptChecked(
  packet(frames.General),
  (prev, next, changed) =>
    prev === undefined && next.revision === 17n && changed === null,
);
assert.throws(
  () => checked.acceptChecked(frames.Delta, () => false),
  /snapshot rejected/,
);
assert.equal(checked.accept(packet(frames.General)), initial);
assert.deepEqual(
  checked.acceptChecked(frames.Delta, (prev, next, changed) => {
    assert.equal(prev, initial);
    assert.deepEqual(changed, [1]);
    assert.equal(next.rows[1].note, "Revised");
    return next.revision === 19n;
  }).rows,
  revised.rows,
);
assert.deepEqual(
  codec.changes(first.checkpoint, 19n, [[1, replacement]]),
  frames.Delta,
);
assert.deepEqual(first.refresh(frames.Delta).rows[1], replacement);

const input = readFileSync(0);
const output = [];
for (let at = 0; at < input.length; ) {
  const n = input.readUInt32LE(at);
  at += 4;
  assert(n <= 8192 && at + n <= input.length);
  let page;
  try {
    page = first.refresh(input.subarray(at, at + n));
  } catch (err) {
    assert(
      err instanceof RangeError ||
        (err instanceof TypeError &&
          err.code === "ERR_ENCODING_INVALID_ENCODED_DATA"),
    );
  }
  const message = input.subarray(at, at + n);
  const guard = codec.receiver(915n);
  const originalPacket = packet(frames.General);
  const before = guard.accept(originalPacket);
  if (page) {
    const expected =
      message.toString("ascii", 0, 4) === "CSD1"
        ? page.rows.flatMap((row, i) => (row === first.rows[i] ? [] : [i]))
        : null;
    const approved = guard.acceptChecked(message, (old, proposal, changed) => {
      assert.equal(old, before);
      assert.equal(proposal.revision, page.revision);
      assert.deepEqual(changed, expected);
      return true;
    });
    assert.deepEqual(approved.rows, page.rows);
  } else if (!message.equals(originalPacket)) {
    let reached = false;
    assert.throws(() =>
      guard.acceptChecked(message, () => {
        reached = true;
        return true;
      }),
    );
    assert(!reached);
    assert.equal(guard.accept(originalPacket), before);
  }
  const response = page
    ? codec.snapshot(page.stream, page.revision, page.rows)
    : new Uint8Array(0);
  const len = Buffer.alloc(4);
  len.writeUInt32LE(response.length);
  output.push(len, response);
  at += n;
}
assert.equal(first.revision, 17n);
assert.equal(first.rows[1].note, null);
process.stdout.write(Buffer.concat(output));
