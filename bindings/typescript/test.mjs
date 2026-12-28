import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  encode,
  decode,
  applyDelta,
  Layout,
  Kind,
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
// Compare relay validation with ordinary decoding, including the Rust
// fixtures at the integer limits and every single-bit mutation.
{
  const relay = new NamedCodec(
    template,
    schema.fields.map((f) => "field" + f.id),
  );
  for (const layout of [Layout.General, Layout.Compact]) {
    const frame = layout === Layout.General ? frames.General : frames.Compact;
    assert.equal(relay.validateFrame(frame, layout), rows.length);
    const stable = relay.prepareFrame(frame, layout);
    assert.deepEqual(stable.pages().frame(0, rows.length), frame);
    for (let bit = 0; bit < 8 * frame.length; bit++) {
      const edited = frame.slice();
      edited[bit >> 3] ^= 1 << (bit & 7);
      let decoded;
      try {
        decoded = decode(schema, edited);
      } catch (err) {
        if (!(err instanceof RangeError || err instanceof TypeError)) throw err;
      }
      if (decoded === undefined || edited[4] !== layout) {
        assert.throws(() => relay.prepareFrame(edited, layout));
        assert.throws(() => relay.validateFrame(edited, layout));
        continue;
      }
      assert.equal(relay.validateFrame(edited, layout), decoded.length);
      const batch = relay.prepareFrame(edited, layout);
      assert.equal(batch.length, decoded.length);
      assert.deepEqual(batch.pages().frame(0, decoded.length), edited);
    }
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
// Non-ASCII and large text must write straight into the frame. Crossing a
// length boundary must shift the encoded data intact for Compact.
{
  const open = { ...words, fields: [{ id: 1, kind: 12 }] };
  const values = [
    "ß",
    "漢",
    "😀",
    "a".repeat(126) + "ß",
    "a".repeat(16382) + "ß",
    "a".repeat(2097150) + "ß",
    "a".repeat(129),
    "ß".repeat(128),
    "😀".repeat(129),
    "b".repeat(257) + "\0",
    "\ufeffe\u0301",
  ];
  const encoder = new TextEncoder();
  const expected = values.map((text) => encoder.encode(text));
  const original = TextEncoder.prototype.encode;
  let copies = 0;
  try {
    TextEncoder.prototype.encode = function (text) {
      copies++;
      return original.call(this, text);
    };
    for (const layout of [1, 3, 4]) {
      for (const [i, value] of values.entries()) {
        const packet = encode(open, [{ 1: value }], layout);
        assert.deepEqual(packet.slice(-expected[i].length), expected[i]);
        assert.deepEqual(decode(open, packet), [{ 1: value }]);
      }
      for (const bad of [
        "\ud800",
        "\udbffx",
        "A".repeat(300) + "\udfff",
        "a".repeat(257) + "\ud800",
      ]) {
        assert.throws(() => encode(open, [{ 1: bad }], layout), RangeError);
      }
    }
    assert.equal(copies, 0, "no intermediate UTF-8 buffers");
  } finally {
    TextEncoder.prototype.encode = original;
  }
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
// A valid first row never allows a relay to skip the last value. Both
// small and wide Compact integers require the shortest canonical form.
for (const [kind, bad] of [
  [Kind.U8, [128, 2]],
  [Kind.I16, [128, 128, 4]],
  [Kind.U32, [128, 0]],
  [Kind.I32, [255, 255, 255, 255, 16]],
  [Kind.U64, [255, 0]],
  [Kind.I64, [...Array(9).fill(255), 2]],
  [Kind.U64, [...Array(10).fill(128), 1]],
  [Kind.Bool, [2]],
  [Kind.Text, [2, 0xc0, 0x80]],
  [Kind.Text, [128, 0]],
  [Kind.Bytes, [4, 1, 2, 3]],
]) {
  const schema = { id: 9, version: 1, fields: [{ id: 1, kind }] };
  const template = encode(schema, []);
  const relay = new NamedCodec(template, ["value"]);
  const data = Uint8Array.of(...template, 0, ...bad);
  const view = new DataView(data.buffer);
  data[4] = Layout.Compact;
  view.setUint32(16, 2, true);
  view.setUint32(20, bad.length + 1, true);
  assert.throws(() => decode(schema, data));
  assert.throws(() => relay.validateFrame(data, Layout.Compact));
  assert.throws(() => relay.prepareFrame(data, Layout.Compact));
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
  const relay = new NamedCodec(
    template,
    schema.fields.map((f) => "field" + f.id),
  );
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
      if (data[4] === Layout.General || data[4] === Layout.Compact) {
        assert.throws(() => relay.validateFrame(data, data[4]));
        assert.throws(() => relay.prepareFrame(data, data[4]));
      }
      verdicts += "0";
      continue;
    }
    assert.deepEqual(encode(schema, result, data[4]), data);
    if (data[4] === Layout.General || data[4] === Layout.Compact) {
      assert.equal(relay.validateFrame(data, data[4]), result.length);
      const batch = relay.prepareFrame(data, data[4]);
      assert.deepEqual(batch.pages().frame(0, result.length), data);
    }
    verdicts += "1";
  }
  console.log(verdicts);
} else {
  console.log(
    "TypeScript verified four layouts, delta, limits and all truncations",
  );
}
