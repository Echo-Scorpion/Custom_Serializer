import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  encode,
  decode,
  applyDelta,
  schemaFromTemplate,
  NamedCodec,
} from "./index.ts";

const schema = {
  id: 413,
  version: 2,
  fields: [
    { id: 1, kind: 12, maxLen: 16, tag: 12 },
    { id: 2, kind: 8 },
    { id: 3, kind: 4 },
    { id: 4, kind: 10 },
    { id: 6, kind: 12, mode: 2, maxLen: 19 },
    { id: 7, kind: 11, mode: 1 },
    { id: 8, kind: 13, maxLen: 5 },
    { id: 9, kind: 9 },
    { id: 10, kind: 1 },
    { id: 11, kind: 2 },
    { id: 12, kind: 3 },
    { id: 13, kind: 5 },
    { id: 14, kind: 6 },
    { id: 15, kind: 7 },
  ],
};
const rows = [
  {
    1: "0001-Ø",
    2: -(1n << 63n),
    3: (1n << 64n) - 1n,
    4: -0,
    7: false,
    8: Uint8Array.of(0, 255, 3),
    9: -1.25,
    10: 255,
    11: 65535,
    12: 4294967295,
    13: -128,
    14: -32768,
    15: -2147483648,
  },
  {
    1: "\ufeff中\0💡",
    2: (1n << 63n) - 1n,
    3: 0n,
    4: 0.125,
    6: null,
    7: null,
    8: new Uint8Array(),
    9: 0,
    10: 0,
    11: 256,
    12: 127,
    13: 127,
    14: 324,
    15: -8910,
  },
  {
    1: "",
    2: -1n,
    3: 128n,
    4: 123.5,
    6: "01.2300",
    7: true,
    8: Uint8Array.of(1, 2, 3, 4, 5),
    9: 3.25,
    10: 1,
    11: 42,
    12: 128,
    13: 0,
    14: 0,
    15: 0,
  },
];
const text = readFileSync(
  new URL("../../vectors/v1.txt", import.meta.url),
  "ascii",
);
const frames = Object.fromEntries(
  text
    .trim()
    .split(/\r?\n/)
    .map((line) => {
      const [name, hex] = line.split(" ");
      return [name, new Uint8Array(Buffer.from(hex, "hex"))];
    }),
);
const template = encode(schema, [], 1);
assert.deepEqual(template, frames.Template);
const imported = schemaFromTemplate(template);
// Compare relay validation against the ordinary reader for every wire kind.
{
  const relay = new NamedCodec(
    template,
    schema.fields.map((f) => "field" + f.id),
  );
  for (let bit = 0; bit < 8 * frames.General.length; bit++) {
    const edited = frames.General.slice();
    edited[bit >> 3] ^= 1 << (bit & 7);
    let rows;
    try {
      rows = decode(schema, edited);
    } catch (err) {
      if (!(err instanceof RangeError || err instanceof TypeError)) throw err;
      assert.throws(() => relay.prepareFrame(edited));
      assert.throws(() => relay.validateFrame(edited));
      continue;
    }
    assert.equal(relay.validateFrame(edited), rows.length);
    const batch = relay.prepareFrame(edited);
    assert.equal(batch.length, rows.length);
    assert.deepEqual(batch.pages().frame(0, rows.length), edited);
  }
}
const badKind = template.slice();
badKind[26] = 255;
for (const invalid of [
  template.slice(0, 23),
  template.slice(0, -1),
  Uint8Array.from([...template, 1]),
  frames.General,
  encode(schema, [], 2),
  badKind,
]) {
  assert.throws(() => schemaFromTemplate(invalid));
}
for (const [i, name] of ["General", "Fixed", "Columnar", "Compact"].entries()) {
  const data = frames[name];
  assert.deepEqual(decode(schema, data), rows);
  assert.deepEqual(decode(imported, data), rows);
  assert.deepEqual(encode(schema, rows, i + 1), data);
  assert.deepEqual(decode(schema, encode(schema, [], i + 1)), []);
  for (let n = 0; n < data.length; n++)
    assert.throws(() => decode(schema, data.subarray(0, n)));
  assert.throws(() => decode(schema, Uint8Array.from([...data, 0])));
  for (const invalid of [
    { 2: 1 },
    { 3: 1n << 64n },
    { 1: "\ud800" },
    { 4: NaN },
    { 7: 0 },
    { 1: "💡".repeat(5) },
    { 999: null },
    { 9: 1e200 },
  ]) {
    assert.throws(() => encode(schema, [{ ...rows[0], ...invalid }], i + 1));
  }
}
const short = frames.Fixed.slice(0, -1);
new DataView(short.buffer).setUint32(
  20,
  short.length - 24 - 12 * schema.fields.length,
  true,
);
assert.throws(() => decode(schema, short), /fixed payload length/);

// Every padding byte belongs to its slot, including the tail after a word.
const slots = {
  id: 12,
  version: 1,
  fields: [
    { id: 1, kind: 12, mode: 2, maxLen: 27 },
    { id: 2, kind: 3 },
  ],
};
for (const item of [{ 2: 7 }, { 1: null, 2: 7 }, { 1: "A", 2: 7 }]) {
  const fixed = encode(slots, [item], 2);
  assert.deepEqual(decode(slots, fixed), [item]);
  for (let i = 49 + (item[1] ? 5 : 0); i < 80; i++) {
    const broken = fixed.slice();
    broken[i] = 1;
    assert.throws(() => decode(slots, broken), RangeError);
  }
}
// A column cannot consume the length or body of the next column.
const crossed = encode(slots, [{ 1: "x", 2: 9 }], 3);
new DataView(crossed.buffer).setUint32(61, 2, true);
assert.throws(() => decode(slots, crossed), RangeError);
const delta = frames.Delta;
const words = {
  id: 104,
  version: 1,
  fields: [{ id: 1, kind: 12, maxLen: 260 }],
};
for (const size of [0, 1, 8, 27, 31, 32, 33, 127, 128, 129, 255]) {
  for (const suffix of ["\0\x7f", "ß", "😀"]) {
    const text = "Q".repeat(size) + suffix;
    for (const layout of [1, 2, 3, 4]) {
      const packet = encode(words, [{ 1: text }], layout);
      assert.deepEqual(decode(words, packet), [{ 1: text }]);
      if (layout === 1)
        assert.deepEqual(packet.slice(40), new TextEncoder().encode(text));
    }
  }
}
for (const value of [
  "a".repeat(261),
  "a".repeat(259) + "ö",
  "b".repeat(127) + "\udefa",
]) {
  assert.throws(() => encode(words, [{ 1: value }], 4), RangeError);
}
const narrow = {
  id: 100,
  version: 1,
  fields: [
    { id: 1, kind: 3 },
    { id: 2, kind: 7 },
  ],
};
for (const n of [
  0, 1, 127, 128, 16383, 16384, 0x7fffffff, 0x80000000, 0xffffffff,
]) {
  const row = { 1: n, 2: (n >>> 1) ^ -(n & 1) };
  for (const layout of [1, 2, 3, 4]) {
    assert.deepEqual(decode(narrow, encode(narrow, [row], layout)), [row]);
  }
}
const maxNarrow = encode(narrow, [{ 1: 0xffffffff, 2: -0x80000000 }], 4);
assert.deepEqual(
  [...maxNarrow.slice(48)],
  [255, 255, 255, 255, 15, 255, 255, 255, 255, 15],
);
for (const end of [52, 57]) {
  for (const value of [0, 16, 127, 128, 255]) {
    const bad = maxNarrow.slice();
    bad[end] = value;
    assert.throws(() => decode(narrow, bad), RangeError);
  }
}
for (const invalid of [
  { 1: 0x100000000, 2: 0 },
  { 1: -1, 2: 0 },
  { 1: 1, 2: 0x80000000 },
  { 1: 1, 2: -0x80000001 },
  { 1: 1n, 2: 0 },
  { 1: 1, 2: 0.25 },
]) {
  assert.throws(() => encode(narrow, [invalid], 4), RangeError);
}
const snapshot = { stream: 915n, revision: 17n, rows };
const next = applyDelta(schema, snapshot, delta);
assert.deepEqual(next, {
  stream: 915n,
  revision: 19n,
  rows: [rows[0], { ...rows[1], 6: "Revised" }, rows[2]],
});
assert.equal(rows[1][6], null);
assert.throws(() => applyDelta(schema, next, delta));
for (let n = 0; n < delta.length; n++)
  assert.throws(() => applyDelta(schema, snapshot, delta.subarray(0, n)));
if (process.argv.includes("--corpus")) {
  const wire = readFileSync(0);
  let verdicts = "";
  for (let pos = 0; pos < wire.byteLength; ) {
    const n = wire.readUInt32LE(pos);
    pos += 4;
    assert.ok(
      n <= 8192 && pos + n <= wire.byteLength && verdicts.length < 100000,
    );
    const data = Uint8Array.from(wire.subarray(pos, pos + n));
    pos += n;
    let result;
    try {
      result = decode(schema, data);
    } catch (error) {
      if (
        !(
          error instanceof RangeError ||
          (error instanceof TypeError &&
            error.code === "ERR_ENCODING_INVALID_ENCODED_DATA")
        )
      )
        throw error;
      verdicts += "0";
      continue;
    }
    assert.deepEqual(encode(schema, result, data[4]), data);
    verdicts += "1";
  }
  console.log(verdicts);
} else {
  console.log(
    "TypeScript verified four layouts, delta, limits and all truncations",
  );
}
