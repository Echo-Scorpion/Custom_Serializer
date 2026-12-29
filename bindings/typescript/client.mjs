import assert from "node:assert/strict";
import { runInNewContext } from "node:vm";
import {
  applyDelta,
  decode,
  schemaFromTemplate,
  encode,
  Layout,
  Kind,
  Mode,
  NamedCodec,
} from "./index.ts";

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
const OtherBytes = runInNewContext("Uint8Array");
{
  // Existing frame APIs require a local byte view. A receiving realm
  // can opt in by making a local copy before passing a foreign frame.
  const frame = new OtherBytes(codec.encode(records));
  const snapshot = new OtherBytes(codec.snapshot(1n, 2n, records));
  const otherTemplate = new OtherBytes(template);
  for (const action of [
    () => new NamedCodec(otherTemplate, names),
    () => schemaFromTemplate(otherTemplate),
    () => decode(schema, frame),
    () => codec.validateFrame(frame),
    () => codec.prepareFrame(frame),
    () => codec.decode(frame),
    () => codec.open(1n, snapshot),
    () => codec.receiver(1n).accept(snapshot),
    () => codec.receiver(1n).acceptChecked(snapshot, () => true),
  ])
    assert.throws(action, /expected byte array/);
  assert.deepEqual(codec.decode(new Uint8Array(frame)), records);
}
// Packed inputs have a common row order. The three tag states consume
// distinct amounts of source data. Offsets count UTF-8 bytes.
{
  const bytes = Uint8Array.of.bind(Uint8Array);
  function offsets(...words) {
    const b = new Uint8Array(4 * words.length);
    const v = new DataView(b.buffer);
    words.forEach((x, i) => v.setUint32(i * 4, x, true));
    return b;
  }
  const stock = new Uint8Array(24);
  records.forEach((r, i) =>
    new DataView(stock.buffer).setBigInt64(i * 8, r.stock, true),
  );
  const columns = [
    {
      fieldId: 2,
      kind: Kind.Text,
      values: new TextEncoder().encode("000-Ø二"),
      offsets: offsets(0, 6, 9, 9),
    },
    { fieldId: 4, kind: Kind.I64, values: stock, tags: bytes(2, 2, 2) },
    { fieldId: 8, kind: Kind.Bool, values: bytes(0, 1), tags: bytes(1, 2, 2) },
    {
      fieldId: 22,
      kind: Kind.Bytes,
      values: bytes(0, 255),
      offsets: offsets(0, 2),
      tags: bytes(0, 1, 2),
    },
  ];
  const expected = codec.encode(records, Layout.Columnar);
  const pack = (input = columns) => codec.encodeColumns(3, input);
  assert.deepEqual(pack(), expected);
  assert.deepEqual(codec.decode(pack()), records);
  const empty = columns.map(({ kind, fieldId }) => ({
    kind,
    fieldId,
    values: bytes(),
    ...(kind >= Kind.Text ? { offsets: offsets(0) } : {}),
  }));
  assert.deepEqual(
    codec.encodeColumns(0, empty),
    codec.encode([], Layout.Columnar),
  );
  const plain = columns.map(
    ({ fieldId, kind, values, offsets: ends, tags }) => ({
      fieldId,
      kind,
      values: values.slice(),
      ...(ends ? { offsets: ends.slice() } : {}),
      ...(tags ? { tags: tags.slice() } : {}),
    }),
  );
  const kept = pack(plain);
  for (const column of plain) {
    column.values.fill(42);
    column.tags?.fill(255);
    column.offsets?.fill(0);
  }
  assert.deepEqual(kept, expected);
  const withField = (i, patch) => columns.with(i, { ...columns[i], ...patch });
  for (const count of [-1, NaN, 0.5, 100001, 2 ** 32, "3"])
    assert.throws(() => codec.encodeColumns(count, columns));
  for (const bad of [
    null,
    [],
    columns.slice(1),
    [...columns, columns[1]],
    columns.toReversed(),
    columns.with(1, columns[0]),
    columns.with(2, null),
    withField(0, { fieldId: 1 }),
    withField(0, { id: 2 }),
    withField(3, { kind: Kind.Text }),
    withField(1, { values: stock.subarray(0, 23) }),
    withField(1, { values: new Uint8Array(25) }),
    withField(1, { values: new Uint16Array(12) }),
    withField(1, { offsets: bytes() }),
    withField(0, { offsets: offsets(0, 5, 9, 9) }), // between the two bytes of Ø
    withField(0, { offsets: offsets(1, 6, 9, 9) }),
    withField(0, { offsets: offsets(0, 9, 9, 9) }),
    withField(0, { offsets: offsets(0, 6, 4, 9) }),
    withField(0, { offsets: offsets(0, 6, 10, 9) }),
    withField(0, { offsets: offsets(0, 6, 6, 6) }),
    withField(0, { offsets: offsets(0, 6, 9) }),
    withField(0, { offsets: offsets(0, 6, 9, 9, 9) }),
    withField(0, { offsets: undefined }),
    withField(0, { offsets: offsets(0, 6, 9, 0xffffffff) }),
    withField(0, { values: columns[0].values.with(8, 255) }),
    withField(1, { tags: bytes(2, 2, 1) }),
    withField(2, { tags: bytes(0, 2, 2) }),
    withField(2, { tags: bytes(2, 2) }),
    withField(2, { values: bytes(0, 2) }),
    withField(2, { tags: bytes(2, 2, 2) }),
    withField(2, { tags: bytes(2, 2, 3) }),
    withField(2, { tags: null }),
    withField(3, { tags: bytes(0, 1, 1) }),
    withField(3, { values: new Uint8Array(5), offsets: offsets(0, 5) }),
    withField(3, { offsets: offsets(0, 2, 2) }),
    withField(3, { [Symbol("extra")]: true }),
  ]) {
    assert.throws(() => pack(bad));
  }
  const fields = Array.from({ length: 11 }, (_, i) => ({
    id: i + 1,
    kind: Kind.Bytes,
  }));
  const wide = new NamedCodec(
    encode({ id: 89, version: 1, fields }, []),
    fields.map((f) => "c" + f.id),
  );
  assert.throws(() => wide.encodeColumns(100000, []), /cell limit/);
  const chunk = new Uint8Array(8 * 1024 * 1024);
  // Alias one buffer so testing the total-size bound costs only one value.
  const large = fields.map(({ id, kind }) => ({
    fieldId: id,
    kind,
    values: chunk,
    offsets: offsets(0, chunk.length),
  }));
  assert.throws(() => wide.encodeColumns(1, large), /byte limit/);
  const bound = new NamedCodec(
    encode({ id: 90, version: 1, fields: [{ ...fields[0], maxLen: 16 }] }, []),
    ["name"],
  );
  assert.throws(() => bound.encodeColumns(1, [large[0]]), /byte limit/);
  assert.throws(() =>
    bound.encodeColumns(1, [
      { ...large[0], values: bytes(), offsets: offsets(0, 0), tags: undefined },
    ]),
  );
  assert.throws(() => pack(withField(1, { offsets: undefined })));
  // The packed floats have to pass the same finite check as ordinary rows.
  for (const [kind, width, set] of [
    [Kind.F32, 4, "setFloat32"],
    [Kind.F64, 8, "setFloat64"],
  ]) {
    const values = new Uint8Array(2 * width),
      v = new DataView(values.buffer);
    const scalar = new NamedCodec(
      encode(
        { id: 45, version: 1, fields: [{ id: 1, kind, mode: Mode.Optional }] },
        [],
      ),
      ["n"],
    );
    const columns = [{ fieldId: 1, kind, values }];
    v[set](0, -0, true);
    for (const n of [NaN, Infinity, -Infinity]) {
      v[set](width, n, true);
      assert.throws(() => scalar.encodeColumns(2, columns));
    }
    v[set](width, -2.5, true);
    assert.deepEqual(
      scalar.encodeColumns(2, columns),
      scalar.encode([{ n: -0 }, { n: -2.5 }], Layout.Columnar),
    );
  }
  // Callers cannot inject an iterator or subclass to forge scalar readings.
  class Trap extends Uint8Array {
    get length() {
      return 0;
    }
    subarray() {
      throw Error("unexpected subclass");
    }
    get buffer() {
      throw Error("unexpected buffer");
    }
  }
  const padded = new Trap(26);
  padded.set(stock, 1);
  const unaligned = new Trap(
    Reflect.get(Object.getPrototypeOf(Uint8Array.prototype), "buffer", padded),
    1,
    24,
  );
  assert.deepEqual(pack(withField(1, { values: unaligned })), expected);
  assert.deepEqual(
    pack(withField(1, { values: new OtherBytes(stock) })),
    expected,
  );
  if (typeof SharedArrayBuffer !== "undefined") {
    const shared = new Uint8Array(new SharedArrayBuffer(24));
    shared.set(stock);
    const frame = pack(withField(1, { values: shared }));
    shared.fill(7);
    assert.deepEqual(frame, expected);
  }
  const detached = stock.slice();
  structuredClone(detached, { transfer: [detached.buffer] });
  assert.throws(() => pack(withField(1, { values: detached })));
  const bool = columns[2].values.slice();
  const changed = withField(2, { values: bool }).with(3, {
    ...columns[3],
    get tags() {
      bool[1] = 7;
      return columns[3].tags;
    },
  });
  assert.throws(() => pack(changed));
  // Authentic typed arrays can still have a prototype with user code.
  // Reading the brand of a later input must leave earlier checks valid.
  bool[1] = 1;
  const guarded = columns[3].values.slice();
  Object.setPrototypeOf(
    guarded,
    new Proxy(
      {},
      {
        getPrototypeOf() {
          bool[1] = 6;
          return Uint8Array.prototype;
        },
      },
    ),
  );
  assert.deepEqual(
    pack(
      withField(2, { values: bool }).with(3, {
        ...columns[3],
        values: guarded,
      }),
    ),
    expected,
  );
  assert.deepEqual(pack(), expected);
}
// A specialized read still consumes exactly one checked cell. Once any
// read fails, a constructor cannot catch the error and keep going.
{
  const spec = {
    id: 988,
    version: 1,
    fields: [
      { id: 1, kind: Kind.U32 },
      { id: 2, kind: Kind.I32, mode: Mode.Nullable },
      { id: 3, kind: Kind.F64 },
      { id: 4, kind: Kind.Bool },
      { id: 5, kind: Kind.Text, mode: Mode.Optional, maxLen: 8 },
      { id: 6, kind: Kind.U16 },
    ],
  };
  const header = encode(spec, []),
    labels = ["a", "b", "c", "d", "e", "f"];
  const input = [
    { a: 0xffffffff, b: -2147483648, c: -0, d: true, e: "Δ🫐", f: 65535 },
    { a: 1, b: null, c: Number.MIN_VALUE, d: false, e: null, f: 3 },
    { a: 2, b: 2147483647, c: 23, d: false, f: 0 },
  ];
  let saved;
  const specialized = new NamedCodec(header, labels, (next) => {
    saved = next;
    const row = { a: next.u32(), b: next.i32(), c: next.f64(), d: next.bool() };
    const text = next.text();
    if (text !== undefined) row.e = text;
    row.f = next();
    return row;
  });
  const legacy = new NamedCodec(header, labels, (next) => {
    const row = {};
    for (const label of labels) {
      const v = next();
      if (v !== undefined) row[label] = v;
    }
    return row;
  });
  for (const layout of Object.values(Layout)) {
    const frame = legacy.encode(input, layout);
    assert.deepEqual(specialized.decode(frame), input);
    assert.deepEqual(legacy.decode(frame), input);
    for (const k of ["u32", "i32", "f64", "bool", "text"])
      assert.throws(() => saved[k](), RangeError);
    const wrong = new NamedCodec(header, labels, (next) => {
      try {
        next.i32();
      } catch {}
      return {
        a: next.u32(),
        b: next.i32(),
        c: next.f64(),
        d: next.bool(),
        e: next.text(),
        f: next(),
      };
    });
    assert.throws(() => wrong.decode(frame), RangeError);
    const interrupted = new NamedCodec(header, labels, (next) => {
      saved = next;
      next.u32();
      throw new Error("abort construction");
    });
    assert.throws(() => interrupted.decode(frame), /abort construction/);
    assert.throws(() => saved.i32(), RangeError);
  }
  const valid = legacy.encode(input.slice(0, 1));
  const origin = header.length;
  for (const change of [
    (d) => d.setUint8(origin + 4, 3),
    (d) => d.setFloat64(origin + 9, Infinity, true),
    (d) => d.setUint8(origin + 17, 2),
    (d) => d.setUint8(origin + 18, 9),
    (d) => d.setUint32(origin + 19, 9, true),
    (d) => d.setUint8(origin + 23, 255),
  ]) {
    const broken = valid.slice();
    change(new DataView(broken.buffer));
    assert.throws(() => specialized.decode(broken));
    assert.throws(() => legacy.decode(broken));
  }
}

{
  // Preserve the input order and count even when a value getter resizes
  // the array. Each entry must be read only once, under the original cap.
  for (const layout of Object.values(Layout)) {
    const changed = (source, property) => {
      let reads = 0;
      const rows = source.slice();
      Object.defineProperty(rows, 1, {
        get() {
          assert.equal(++reads, 1);
          return source[1];
        },
      });
      rows[0] = {
        ...source[0],
        get [property]() {
          rows.length = 1;
          return source[0][property];
        },
      };
      return rows;
    };
    assert.deepEqual(
      codec.encode(changed(records, "sku"), layout),
      codec.encode(records, layout),
    );
    assert.deepEqual(
      codec.snapshot(2n, 7n, changed(records, "sku"), layout),
      codec.snapshot(2n, 7n, records, layout),
    );
    assert.deepEqual(
      encode(schema, changed(numeric, 2), layout),
      encode(schema, numeric, layout),
    );
  }
}
{
  const local = template.slice();
  const supplied = names.slice();
  let calls = 0;
  Object.defineProperty(supplied, 0, {
    get() {
      local.fill(0);
      return ++calls === 1 ? names[0] : "stock";
    },
  });
  const captured = new NamedCodec(local, supplied);
  assert.equal(calls, 1);
  assert.deepEqual(captured.encode(records), codec.encode(records));
}
{
  // The public numeric schema is caller-owned, including the fields.
  for (const layout of Object.values(Layout)) {
    const fields = schema.fields.map((f) => ({ ...f }));
    const row = {
      ...numeric[0],
      get 2() {
        fields[1].kind = Kind.Bool;
        fields.length = 1;
        return numeric[0][2];
      },
    };
    assert.deepEqual(
      encode({ ...schema, fields }, [row], layout),
      encode(schema, [numeric[0]], layout),
    );
  }
}
{
  // Derive the byte count from the actual slice for all layouts.
  class Misleading extends Uint8Array {
    get length() {
      return 1;
    }
    get byteLength() {
      throw new Error("unexpected getter");
    }
    get buffer() {
      throw new Error("unexpected getter");
    }
  }
  const bytes = new Uint8Array([7, 0, 255, 9, 8, 1]);
  for (const layout of Object.values(Layout)) {
    const row = { ...records[2], raw: new Misleading(bytes.buffer, 1, 2) };
    assert.deepEqual(
      codec.encode([row], layout),
      codec.encode([records[2]], layout),
    );
    assert.throws(
      () =>
        codec.encode([{ ...row, raw: new Misleading(bytes.buffer) }], layout),
      RangeError,
    );
  }
}

for (const layout of Object.values(Layout)) {
  const expected = encode(schema, numeric, layout);
  assert.deepEqual(codec.encode(records, layout), expected);
  assert.deepEqual(codec.decode(expected), records);
}
console.log("Named records match ID records in every layout");

// Compact is an explicit preparation choice. A selection preserves the
// requested order, including repeated positions and all three presence states.
{
  const compact = codec.prepare(records, Layout.Compact);
  const order = [2, 1, 0, 2];
  const selected = order.map((i) => records[i]);
  const expected = codec.encode(selected, Layout.Compact);
  assert.deepEqual(compact.select(order), expected);
  assert.deepEqual(
    compact.pages(order).snapshot(8n, 90n, 0, order.length),
    codec.snapshot(8n, 90n, selected, Layout.Compact),
  );
  for (const unsupported of [0, Layout.Fixed, Layout.Columnar, 5, null, NaN])
    assert.throws(() => codec.prepare(records, unsupported));
}

// Sparse edits preserve the original Compact rows. CSD1 replacement
// payloads always use General, even for the empty heartbeat.
{
  const rows = Array.from({ length: 128 }, (_, i) => records[i % 3]);
  const before = codec.prepare(rows, Layout.Compact);
  const patch = codec.prepare([records[2]], Layout.Compact);
  const edited = before.replaced([1], patch);
  const expected = codec.encode(rows.with(1, records[2]), Layout.Compact);
  assert.deepEqual(edited.pages().frame(0, rows.length), expected);
  assert.deepEqual(
    before.pages().frame(0, rows.length),
    codec.encode(rows, Layout.Compact),
  );
  const general = codec.prepare([records[2]]);
  assert.throws(() => before.replaced([1], general));
  assert.throws(() => general.replaced([0], patch));
  const base = { stream: 8n, revision: 1n, count: rows.length };
  for (const indices of [[], [1]])
    assert.throws(() => edited.changes(base, 2n, indices), /General/);
  const open = codec.open(base.stream, edited.snapshot(8n, 1n, [0, 1]));
  const update = general.changes(open.checkpoint, 2n, [0], [0]);
  assert.deepEqual(open.refresh(update).rows, [records[2], records[2]]);
}

// Capture the exact input slice, then forget the source. A caller's
// destination has sentinels on both sides of the written prefix.
{
  const layout = Layout.Compact;
  const compact = codec.encode(records, layout);
  const source = new Uint8Array(compact.length + 5).fill(0xee);
  source.set(compact, 3);
  const input = source.subarray(3, 3 + compact.length);
  assert.equal(codec.validateFrame(input, layout), records.length);
  const archived = codec.prepareFrame(input, layout);
  source.fill(0);
  assert.equal(
    archived.allocatedBytes,
    compact.length + 4 * (records.length + 1),
  );
  const pages = archived.pages();
  assert.deepEqual(pages.frame(0, records.length), compact);
  const dst = new Uint8Array(pages.frameByteLength(1, 3) + 4).fill(0xcc);
  const out = pages.frameInto(dst.subarray(2), 1, 3);
  assert.deepEqual(out, codec.encode(records.slice(1), layout));
  assert.equal(dst[1], 0xcc);
  assert.equal(dst.at(-2), 0xcc);
  assert.deepEqual(pages.frame(2, 2), codec.encode([], layout));
  for (const other of [Layout.General, Layout.Fixed, Layout.Columnar]) {
    const data = codec.encode(records, other);
    assert.throws(() => codec.validateFrame(data, layout));
    assert.throws(() => codec.prepareFrame(data, layout));
    assert.throws(() => codec.validateFrame(compact, other));
    assert.throws(() => codec.prepareFrame(compact, other));
    if (other !== Layout.General) {
      assert.throws(() => codec.validateFrame(data, other));
      assert.throws(() => codec.prepareFrame(data, other));
    }
  }
  assert.throws(() => codec.validateFrame(compact));
  assert.throws(() => codec.prepareFrame(compact));
  for (let i = 0; i < compact.length; i++) {
    const cut = compact.slice(0, i);
    if (i >= template.length)
      new DataView(cut.buffer).setUint32(20, i - template.length, true);
    assert.throws(() => codec.validateFrame(cut, layout));
    assert.throws(() => codec.prepareFrame(cut, layout));
  }
}

{
  const frame = codec.encode(records);
  const padded = new Uint8Array(frame.length + 17);
  padded.set(frame, 3);
  const relay = codec.prepareFrame(padded.subarray(3, 3 + frame.length));
  padded.fill(0);
  assert.deepEqual(
    relay.select([1, 0, 1]),
    codec.encode([records[1], records[0], records[1]]),
  );
  assert.deepEqual(relay.pages().frame(0, 3), frame);
  assert.equal(codec.prepareFrame(template).length, 0);
  for (const mode of [Layout.Fixed, Layout.Columnar, Layout.Compact])
    assert.throws(() => codec.prepareFrame(codec.encode(records, mode)));
  assert.throws(() => codec.prepareFrame(codec.snapshot(1n, 2n, records)));
  assert.throws(() => codec.prepareFrame([...frame]));
  assert.throws(() => codec.prepareFrame(new Uint8Array([...frame, 0])));
  for (let i = 0; i < frame.length; i++) {
    assert.throws(() => codec.prepareFrame(frame.subarray(0, i)));
    const edited = frame.slice();
    edited[i] ^= 128;
    let valid;
    try {
      codec.decode(edited);
      valid = true;
    } catch (err) {
      if (!(err instanceof RangeError || err instanceof TypeError)) throw err;
      valid = false;
    }
    if (valid)
      assert.deepEqual(
        codec.prepareFrame(edited).pages().frame(0, records.length),
        edited,
      );
    else assert.throws(() => codec.prepareFrame(edited));
  }
}

// The same non-zero-offset view must describe the same frame at every
// entry point. Row bytes belong to the reader even with a Buffer source.
{
  class Subclass extends Uint8Array {
    get byteOffset() {
      return 0;
    }
    get length() {
      return 1;
    }
    get buffer() {
      throw new Error("unexpected getter");
    }
    subarray() {
      throw new Error("unexpected subclass call");
    }
  }
  const windowOf = (part) => {
    const buffer = new ArrayBuffer(part.byteLength + 7);
    const input = new Subclass(buffer, 3, part.byteLength);
    input.set(part);
    return input;
  };
  assert.deepEqual(
    schemaFromTemplate(windowOf(template)),
    schemaFromTemplate(template),
  );
  const unusual = windowOf(codec.encode(records));
  assert.equal(codec.validateFrame(unusual), records.length);
  unusual[0] ^= 1;
  assert.throws(() => codec.validateFrame(unusual));
  for (const layout of Object.values(Layout)) {
    const packet = codec.encode(records, layout);
    const bytes = windowOf(packet);
    assert.deepEqual(codec.decode(bytes), records);
    assert.deepEqual(decode(schema, bytes), numeric);
    const fromBuffer = Buffer.from(packet);
    const result = codec.decode(fromBuffer);
    fromBuffer.fill(0);
    assert.deepEqual(result, records);
    assert.throws(() => codec.decode(windowOf(packet.slice(0, -1))));
    const snapshot = windowOf(codec.snapshot(93n, 5n, records, layout));
    const base = codec.open(93n, snapshot);
    const patch = windowOf(
      codec.changes(base.checkpoint, 6n, [[1, records[2]]]),
    );
    const changed = [records[0], records[2], records[2]];
    const receiver = codec.receiver(93n);
    assert.deepEqual(receiver.accept(snapshot).rows, records);
    assert.deepEqual(receiver.accept(patch).rows, changed);
    assert.deepEqual(base.refresh(patch).rows, changed);
    assert.deepEqual(
      base.refresh(windowOf(codec.snapshot(93n, 6n, changed, layout))).rows,
      changed,
    );
    const old = { stream: 93n, revision: 5n, rows: numeric };
    assert.deepEqual(applyDelta(schema, old, patch).rows, [
      numeric[0],
      numeric[2],
      numeric[2],
    ]);
    if (typeof SharedArrayBuffer !== "undefined") {
      const copy = new Uint8Array(new SharedArrayBuffer(packet.byteLength));
      copy.set(packet);
      const rows = codec.decode(copy);
      copy.fill(0);
      assert.deepEqual(rows, records);
    }
  }
}

// Compare cell decoding with the platform's fatal decoder at the legal
// lead/second-byte boundaries. Keep the BOM and check the exact cell end.
{
  const spec = { id: 91, version: 1, fields: [{ id: 1, kind: Kind.Text }] };
  const text = new NamedCodec(encode(spec, []), ["label"]);
  const expected = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
  const frames = new Map();
  function compare(bytes) {
    const size = bytes.length;
    let packet = frames.get(size);
    if (!packet) {
      packet = text.encode([{ label: ".".repeat(size) }]);
      frames.set(size, packet);
    }
    packet.set(bytes, packet.length - size);
    let label;
    try {
      label = expected.decode(bytes);
    } catch (error) {
      assert(error instanceof TypeError);
      assert.throws(
        () => text.decode(packet),
        (caught) => caught instanceof TypeError && caught.code === error.code,
      );
      return;
    }
    assert.equal(text.decode(packet)[0].label, label);
  }
  for (let lead = 0; lead < 256; ++lead) {
    const n = lead < 0xc0 ? 1 : lead < 0xe0 ? 2 : lead < 0xf0 ? 3 : 4;
    for (const next of [0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0])
      compare(Uint8Array.of(lead, next, 0x80, 0xbf).subarray(0, n));
  }
  for (const n of [
    0, 1, 29, 30, 31, 32, 33, 44, 45, 46, 47, 48, 49, 124, 125, 128,
  ]) {
    const prefix = new Uint8Array(n).fill(65);
    for (const part of [
      "\u0000",
      "\ufeff",
      "¢",
      "零",
      "💡",
      String.fromCodePoint(0x10ffff),
    ]) {
      const payload = new TextEncoder().encode(part);
      for (let end = 1; end <= payload.length; end++)
        compare(Uint8Array.of(...prefix, ...payload.subarray(0, end)));
      for (let i = 1; i < payload.length; i++) {
        const damaged = payload.slice();
        damaged[i] = 65;
        compare(Uint8Array.of(...prefix, ...damaged));
      }
    }
  }
  for (const layout of Object.values(Layout)) {
    const bounded = new NamedCodec(
      encode({ ...spec, fields: [{ ...spec.fields[0], maxLen: 128 }] }, []),
      ["label"],
    );
    const samples = [
      "\ufeffX",
      "ÿ".repeat(24),
      "💡".repeat(12),
      "Å\0二💡".repeat(10),
      "A".repeat(125) + "零",
    ];
    const rows = samples.map((label) => ({ label }));
    assert.deepEqual(bounded.decode(bounded.encode(rows, layout)), rows);
  }
}

// Validation must catch malformed text even when the affected row is skipped.
{
  const text = new NamedCodec(
    encode({ id: 22, version: 3, fields: [{ id: 1, kind: Kind.Text }] }, []),
    ["value"],
  );
  for (const n of [0, 1, 2, 3, 4, 7, 8, 15, 16, 31, 32, 33, 64, 4097]) {
    const prefix = "A".repeat(n);
    for (const value of [
      prefix + "\0",
      prefix + "č零",
      prefix + "💡",
      prefix + "\ufeff",
    ]) {
      const input = [{ value: "safe" }, { value }, { value: "end" }];
      const packet = text.encode(input);
      assert.deepEqual(text.prepareFrame(packet).pages().frame(0, 3), packet);
      assert.deepEqual(text.decode(packet), input);
    }
    // The invalid byte appears at each possible alignment, including the end.
    const rows = [{ value: "ok" }, { value: prefix + "ABCD" }];
    const packet = text.encode(rows);
    for (const bytes of [
      [0x80],
      [0xff],
      [0xc0, 0x80],
      [0xed, 0xa0, 0x80],
      [0xe2, 0x80],
      [0xf4, 0x90, 0x80, 0x80],
    ]) {
      const bad = packet.slice();
      bad.set(bytes, bad.length - bytes.length);
      assert.throws(() => text.decode(bad));
      assert.throws(() => text.prepareFrame(bad));
    }
  }
}

// Prepared captures own their byte storage and preserve requested order.
{
  const source = records.map((r) => structuredClone(r));
  const batch = codec.prepare(source);
  assert.equal(batch.length, 3);
  const ordered = [2, 0, 2, 1];
  const pages = batch.pages(ordered);
  const first = ordered.map((i) => records[i]);
  ordered.fill(0);
  source[2].raw.fill(0);
  source[1].sku = "mutated";
  source.length = 0;
  assert(Object.isFrozen(batch) && Object.isFrozen(pages));
  assert.equal(pages.length, 4);
  for (let i = 0; i <= pages.length; i++)
    for (let j = i; j <= pages.length; j++) {
      const expected = first.slice(i, j);
      const written = pages.frame(i, j);
      assert.deepEqual(written, codec.encode(expected));
      written.fill(0xa5);
      assert.deepEqual(
        pages.snapshot(9n, 11n, i, j),
        codec.snapshot(9n, 11n, expected),
      );
    }
  assert.deepEqual(batch.pages().frame(0, 3), codec.encode(records));
  assert.deepEqual(batch.select([2, 0, 2, 1]), codec.encode(first));
  assert.deepEqual(batch.select([]), template);
  assert.deepEqual(
    batch.snapshot(15n, 9n, [1, 0]),
    codec.snapshot(15n, 9n, [records[1], records[0]]),
  );
  const empty = codec.prepare([]);
  assert.deepEqual(
    empty.pages().snapshot(0n, 0n, 0, 0),
    codec.snapshot(0n, 0n, []),
  );
  const base = { stream: 2n ** 64n - 1n, revision: 2n ** 64n - 2n, count: 3 };
  const next = base.revision + 1n;
  for (const pos of [[], [1], [0, 1, 2]])
    assert.deepEqual(
      batch.changes(base, next, pos),
      codec.changes(
        base,
        next,
        pos.map((i) => [i, records[i]]),
      ),
    );
  const patch = codec.prepare([records[2], records[0]]);
  const updated = batch.replaced([0, 2], patch);
  const expected = codec.changes(base, next, [
    [0, records[2]],
    [2, records[0]],
  ]);
  assert.deepEqual(updated.changes(base, next, [0, 2]), expected);
  assert.deepEqual(patch.changes(base, next, [0, 2], [0, 1]), expected);
  assert.deepEqual(
    patch.changes(base, next, [0, 1, 2], [0, 1, 0]),
    codec.changes(base, next, [
      [0, records[2]],
      [1, records[0]],
      [2, records[2]],
    ]),
  );
  assert.deepEqual(
    updated.pages().frame(0, 3),
    codec.encode(records.toReversed()),
  );
  assert.deepEqual(batch.pages().frame(0, 3), codec.encode(records));
  assert.deepEqual(
    batch.replaced([], empty).pages().frame(0, 3),
    codec.encode(records),
  );
  assert.deepEqual(
    batch.replaced([0, 1, 2], batch).select([2, 0]),
    codec.encode([records[2], records[0]]),
  );
  for (const bad of [
    [0, 0],
    [1, 0],
    [-1, 1],
    [0, 3],
    [0, true],
    [0, 1.1],
    [0],
    [0, 1, 2],
  ]) {
    assert.throws(() => batch.replaced(bad, patch));
    assert.throws(() => batch.changes(base, next, bad, [1, 0]));
  }
  for (const bad of [
    [true],
    ["0"],
    [3],
    [-1],
    [NaN],
    [Infinity],
    Array(1),
    Array(100001),
    new Uint8Array(1),
    null,
  ]) {
    assert.throws(() => batch.select(bad));
    assert.throws(() => batch.pages(bad));
    assert.throws(() => batch.snapshot(1n, 2n, bad));
    assert.throws(() => batch.changes(base, next, [0], bad));
  }
  for (const bad of [
    [1, 0],
    [-1, 0],
    [0, 5],
    [0, 1.1],
    [1, true],
  ]) {
    assert.throws(() => pages.frame(...bad));
    assert.throws(() => pages.snapshot(0n, 1n, ...bad));
  }
  assert.throws(() => batch.changes(base, base.revision, []));
  assert.throws(() =>
    batch.changes({ ...base, count: 100001 }, next, [0], [0]),
  );
  assert.throws(() => patch.changes(base, next, [0]));
  assert.throws(() => batch.snapshot(-1n, 0n, []));
  assert.throws(() => batch.pages().snapshot(0n, 0, 0, 0));
  assert.throws(() => batch.replaced([0], {}));
  const altered = encode({ ...schema, version: 3 }, []);
  const other = new NamedCodec(altered, names);
  assert.throws(() => batch.replaced([0], other.prepare([records[0]])));
  assert.throws(() => codec.prepare([{ ...records[0], extra: 3 }]));
  assert.throws(() =>
    codec.prepare([records[0], { ...records[1], sku: "123456789" }]),
  );
  const wide = new NamedCodec(
    encode({ id: 300, version: 1, fields: [{ id: 1, kind: Kind.Bytes }] }, []),
    ["data"],
  );
  const one = wide.prepare([{ data: new Uint8Array(4096) }]);
  assert.throws(() => one.select(Array(16384).fill(0)));
  const readOnce = [1];
  let calls = 0;
  Object.defineProperty(readOnce, "0", {
    get() {
      return ++calls === 1 ? 2 : 100;
    },
  });
  assert.deepEqual(batch.select(readOnce), codec.encode([records[2]]));
  assert.equal(calls, 1);
}
console.log(
  "Prepared frames, pages, patches and deltas agree with ordinary encoding",
);

// Sparse edits can be repeated, including using an edited batch as a patch.
// Check output after every edit, with old pages and a second schema still live.
{
  let rows = Array.from({ length: 521 }, (_, i) => records[i % 3]);
  let batch = codec.prepareFrame(codec.encode(rows));
  const initial = batch.pages(),
    start = codec.encode(rows);
  const keys = { stream: 11n, revision: 2n, count: rows.length };
  const alternate = new NamedCodec(
    encode({ ...schema, version: 5 }, []),
    names,
  );
  for (let step = 0; step < 96; step++) {
    const positions = [
      ...new Set([0, (step * 5) % 520, 520, (step * 23) % 521]),
    ].sort((a, b) => a - b);
    const patch = positions.map((i) => records[(i + step) % 3]);
    const saved = batch.pages([520, 0, 1, 520]),
      original = saved.frame(0, 4);
    const next = batch.replaced(positions, codec.prepare(patch));
    for (const i of positions) rows[i] = records[(i + step) % 3];
    const expected = codec.encode(rows);
    assert.deepEqual(next.pages().frame(0, rows.length), expected);
    assert.deepEqual(
      next.changes(keys, 3n, positions),
      codec.changes(
        keys,
        3n,
        positions.map((i) => [i, rows[i]]),
      ),
    );
    const order = [
      520,
      5,
      4,
      2,
      0,
      1,
      2,
      5,
      ...positions,
      ...positions.toReversed(),
    ];
    assert.deepEqual(
      next.snapshot(11n, 3n, order),
      codec.snapshot(
        11n,
        3n,
        order.map((i) => rows[i]),
      ),
    );
    const from = (step * 19) % 489;
    assert.deepEqual(
      next.pages().frame(from, from + 32),
      codec.encode(rows.slice(from, from + 32)),
    );
    assert.deepEqual(next.pages().frame(from, from), template);
    assert.deepEqual(
      next.pages(order).frame(1, 4),
      codec.encode(order.slice(1, 4).map((i) => rows[i])),
    );
    assert.throws(() => next.replaced([3], alternate.prepare([records[0]])));
    assert.deepEqual(saved.frame(0, 4), original);
    batch = next;
  }
  const dest = codec
    .prepare([records[2], ...rows, records[0]])
    .replaced([0], codec.prepare([records[1]]));
  const targets = rows.map((_, i) => i + 1);
  const final = dest.replaced(targets, batch);
  assert.deepEqual(
    final.pages().frame(0, rows.length + 2),
    codec.encode([records[1], ...rows, records[0]]),
  );
  assert.deepEqual(initial.frame(0, rows.length), start);
  const wide = new NamedCodec(
    encode({ id: 301, version: 1, fields: [{ id: 1, kind: Kind.Bytes }] }, []),
    ["data"],
  );
  const narrow = wide.prepare(Array(500).fill({ data: new Uint8Array() }));
  assert.equal(
    narrow.allocatedBytes,
    wide.encode(Array(500).fill({ data: new Uint8Array() })).length + 501 * 4,
  );
  const changed = narrow.replaced(
    [100],
    wide.prepare([{ data: new Uint8Array(4096) }]),
  );
  assert.equal(changed.allocatedBytes, narrow.allocatedBytes + 4100);
  const sameSlot = changed.replaced(
    [100],
    wide.prepare([{ data: new Uint8Array(30) }]),
  );
  assert.equal(sameSlot.allocatedBytes, narrow.allocatedBytes + 34);
  const many = sameSlot.replaced(
    [125],
    wide.prepare([{ data: new Uint8Array(65536) }]),
  );
  assert.equal(
    many.allocatedBytes,
    many.pages().frame(0, 500).length + 501 * 4,
  );
  assert.throws(() =>
    changed.pages(Array(16384).fill(100)).snapshot(1n, 2n, 0, 16384),
  );
  assert.deepEqual(
    changed.select([100, 99, 100]),
    wide.encode([
      { data: new Uint8Array(4096) },
      { data: new Uint8Array() },
      { data: new Uint8Array(4096) },
    ]),
  );
}

// Returning a caller-owned view never grants access to prepared storage.
{
  const rows = Array.from({ length: 210 }, (_, i) => records[i % 3]);
  const prepared = codec
    .prepare(rows)
    .replaced([5], codec.prepare([records[0]]));
  rows[5] = records[0];
  for (const order of [undefined, [0, 5, 209, 1, 100, 2, 5, 6, 7, 5, 5]]) {
    const pages = prepared.pages(order);
    const items = order ? order.map((i) => rows[i]) : rows;
    for (const [lo, hi] of [
      [0, 0],
      [0, items.length],
      [1, 4],
      [3, 9],
      [5, 6],
    ]) {
      const frame = codec.encode(items.slice(lo, hi));
      const packet = codec.snapshot(22n, 44n, items.slice(lo, hi));
      assert.equal(pages.frameByteLength(lo, hi), frame.length);
      assert.equal(pages.snapshotByteLength(lo, hi), packet.length);
      for (const [expected, write] of [
        [frame, (dst) => pages.frameInto(dst, lo, hi)],
        [packet, (dst) => pages.snapshotInto(dst, 22n, 44n, lo, hi)],
      ]) {
        const n = expected.length;
        const offset = Buffer.alloc(n + 17, 0xcd);
        const exact = offset.subarray(4, n + 4);
        class Custom extends Uint8Array {
          get byteLength() {
            return 2 * n;
          }
          get byteOffset() {
            return 0;
          }
        }
        const tooSmall = new Custom(offset.buffer, 4, n - 1);
        assert.throws(() => write(tooSmall));
        assert.deepEqual(offset, Buffer.alloc(n + 17, 0xcd));
        const inBounds = new Custom(offset.buffer, 4, n);
        assert.equal(write(inBounds).byteOffset, 4);
        assert.deepEqual(offset.subarray(0, 4), Buffer.alloc(4, 0xcd));
        offset.fill(0xcd);
        const guard = offset.slice();
        for (const bad of [
          undefined,
          null,
          [],
          new Int8Array(n),
          new DataView(new ArrayBuffer(n)),
          exact.subarray(1),
        ]) {
          assert.throws(() => write(bad));
          assert.deepEqual(offset, Buffer.alloc(n + 17, 0xcd));
        }
        // Keep the caller's subclass from intercepting internal row segments.
        exact.set = () => {
          throw Error("retained bytes escaped");
        };
        const written = write(exact);
        assert.equal(written.buffer, offset.buffer);
        assert.equal(written.byteOffset, exact.byteOffset);
        assert.deepEqual(written, expected);
        written.fill(122);
        assert.deepEqual(guard.subarray(4, n + 4), Buffer.alloc(n, 122));
        assert.deepEqual(write(offset.subarray(4)), expected);
        assert.deepEqual(offset.subarray(0, 4), Buffer.alloc(4, 0xcd));
        assert.deepEqual(offset.subarray(n + 4), Buffer.alloc(13, 0xcd));
        assert.deepEqual(write(new Uint8Array(n)), expected);
      }
    }
    const before = new Uint8Array(400).fill(55);
    assert.throws(() => pages.frameInto(before, 1, pages.length + 1));
    assert.throws(() => pages.snapshotInto(before, 0n, -1n, 0, 2));
    assert.throws(() => pages.snapshotInto(before, 2n ** 64n, 1n, 0, 1));
    assert.deepEqual(before, new Uint8Array(400).fill(55));
    assert.deepEqual(pages.frame(0, pages.length), codec.encode(items));
  }
}

// A generated row constructor only receives checked cells. Replacing it with
// stale code that reads too many or too few cells must fail at the row boundary.
let built = 0;
const mapped = new NamedCodec(template, names, (next) => {
  built++;
  const row = { sku: next(), stock: next(), ready: next() };
  const raw = next();
  if (raw !== undefined) row.raw = raw;
  return row;
});
const strings = [
  "",
  "\0a\x7f",
  "\ufeff",
  "最高",
  "é",
  "😀",
  "01234567",
  "A🔥x",
];
const textRows = strings.map((sku) => ({ ...records[0], sku }));
const wire = codec.encode(textRows);
assert.deepEqual(mapped.decode(wire), textRows);
assert.equal(built, textRows.length);
for (const layout of Object.values(Layout)) {
  const frame = codec.encode(records, layout);
  built = 0;
  assert.deepEqual(mapped.decode(frame), records);
  assert.equal(built, records.length);
  const short = new NamedCodec(template, names, (next) => {
    next();
    return {};
  });
  const long = new NamedCodec(template, names, (next) => {
    for (let i = 0; i < names.length; ++i) next();
    assert.throws(next, RangeError);
    return {};
  });
  assert.throws(() => short.decode(frame), RangeError);
  assert.throws(() => long.decode(frame), RangeError);
  for (let i = 0; i < frame.length; i++)
    assert.throws(() => mapped.decode(frame.subarray(0, i)));
}
for (const consume of [0, 3, 5]) {
  const stale = new NamedCodec(template, names, (next) => {
    for (let i = 0; i < consume; i++) next();
    return {};
  });
  assert.throws(() => stale.decode(wire), RangeError);
}
const badText = codec.encode([{ ...records[0], sku: "abc" }]);
badText[24 + 4 * 12 + 4 + 2] = 0x80;
assert.throws(() => mapped.decode(badText));
const badDescriptor = wire.slice();
badDescriptor[24 + 12 + 8] ^= 1;
assert.throws(() => mapped.decode(badDescriptor), RangeError);
// Exhaust every short ASCII tail and both sides of the decoder cutoff.
const textCodec = new NamedCodec(
  encode(
    { id: 8, version: 1, fields: [{ id: 1, kind: Kind.Text, maxLen: 48 }] },
    [],
  ),
  ["label"],
  (next) => ({ label: next() }),
);
for (let n = 0; n <= 40; n++) {
  const label = Array.from({ length: n }, (_, j) =>
    String.fromCharCode((j * 97 + n) % 128),
  ).join("");
  for (const layout of Object.values(Layout)) {
    const packet = textCodec.encode([{ label }], layout);
    assert.deepEqual(textCodec.decode(packet), [{ label }]);
    const payload =
      36 +
      (layout === Layout.Columnar ? 8 : 0) +
      (layout === Layout.Compact ? 1 : 4);
    for (let i = 0; i < n; i++) {
      const bad = packet.slice();
      bad[payload + i] = 0x80;
      assert.throws(() => textCodec.decode(bad));
    }
    const mixed = [{ label: label + "π" }];
    assert.deepEqual(textCodec.decode(textCodec.encode(mixed, layout)), mixed);
  }
}
const original = Buffer.from(template);
const strict = new NamedCodec(original, names);
original.fill(0);
assert.deepEqual(strict.decode(wire), textRows);

for (const key of [
  "",
  1,
  "ready",
  "__proto__",
  "constructor",
  "prototype",
  ...Object.getOwnPropertyNames(Object.prototype),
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
for (const invalid of ["", new Uint8Array(), null, { length: 0 }]) {
  assert.throws(() => codec.encode(invalid), RangeError);
  assert.throws(() => codec.snapshot(stream, 7n, invalid), RangeError);
  assert.throws(() => codec.changes(first.checkpoint, 8n, invalid), RangeError);
}
for (const invalid of [
  [0, records[0], records[1]],
  [0],
  new Set([0, records[0]]),
  null,
]) {
  assert.throws(
    () => codec.changes(first.checkpoint, 8n, [invalid]),
    RangeError,
  );
}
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
// A well-formed wrong key can preserve every numeric total. Rejecting
// that update must leave the exact packet and its checkpoint eligible.
{
  const receiver = codec.receiver(stream);
  const calls = [];
  function approve(prior, next, positions) {
    calls.push([prior, next, positions]);
    if (positions === null) return true;
    assert(Object.isFrozen(positions));
    return positions.every((i) => prior.rows[i].sku === next.rows[i].sku);
  }
  const start = receiver.acceptChecked(firstBytes, approve);
  assert.deepEqual(calls, [[undefined, start, null]]);
  const wrong = codec.changes(start.checkpoint, 8n, [
    [1, { ...records[1], sku: "other" }],
  ]);
  assert.throws(
    () => receiver.acceptChecked(wrong, approve),
    /snapshot rejected/,
  );
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[1][2], [1]);
  assert.equal(receiver.acceptChecked(firstBytes, approve), start);
  assert.deepEqual(calls.at(-1), [start, start, []]);
  const fixed = { ...records[1], stock: 42n };
  const valid = codec.changes(start.checkpoint, 8n, [
    [1, fixed],
    [2, records[2]],
  ]);
  const after = receiver.acceptChecked(valid, approve);
  assert.deepEqual(calls.at(-1), [start, after, [1, 2]]);
  assert.equal(after.rows[0], start.rows[0]);
  assert.deepEqual(start.rows, records);
  assert.deepEqual(after.rows, [records[0], fixed, records[2]]);
  after.rows[2].raw.fill(4);
  assert.deepEqual(after.rows[2], records[2]);
  const empty = codec.changes(after.checkpoint, 9n, []);
  const last = receiver.acceptChecked(empty, approve);
  assert.deepEqual(calls.at(-1), [after, last, []]);
  assert.equal(last.revision, 9n);
  // A verified empty delta can keep a previously frozen row array.
  assert.equal(last.rows, after.rows);
  assert(Object.isFrozen(last.rows));
  // A full replacement must be separately validated before publication.
  const all = codec.changes(
    last.checkpoint,
    10n,
    records.map((r, i) => [i, r]),
  );
  const invalid = all.slice();
  const view = new DataView(invalid.buffer);
  view.setUint32(40, 0, true); // Duplicate the first position.
  for (const bad of [invalid, all.subarray(0, 47), all.slice(0, -1)]) {
    const count = calls.length;
    assert.throws(() => receiver.acceptChecked(bad, approve));
    assert.equal(calls.length, count);
  }
  const padded = new Uint8Array(all.length + 6);
  padded.set(all, 3);
  const packet = padded.subarray(3, all.length + 3);
  assert.throws(
    () => receiver.acceptChecked(packet, () => false),
    /snapshot rejected/,
  );
  const complete = receiver.acceptChecked(packet, approve);
  assert.deepEqual(calls.at(-1), [last, complete, [0, 1, 2]]);
  padded.fill(0);
  assert.deepEqual(complete.rows, records);
  assert(
    Object.isFrozen(complete.rows) && complete.rows.every(Object.isFrozen),
  );
  assert.notEqual(last.rows, complete.rows);
  assert.equal(last.rows[1].stock, 42n);
  complete.rows[2].raw.fill(5);
  assert.deepEqual(complete.rows, records);
}

// A caller-owned, mutable page cannot share an empty delta's output array.
{
  const snapshot = codec.open(stream, firstBytes);
  const fresh = snapshot.refresh(codec.changes(snapshot.checkpoint, 8n, []));
  assert.notEqual(fresh.rows, snapshot.rows);
  snapshot.rows.pop();
  assert.deepEqual(fresh.rows, records);
}

{
  const reader = mapped.receiver(stream);
  for (const value of [
    false,
    1,
    "approved",
    null,
    undefined,
    {},
    Promise.resolve(true),
  ])
    assert.throws(
      () => reader.acceptChecked(firstBytes, () => value),
      /snapshot rejected/,
    );
  assert.throws(
    () => reader.acceptChecked(firstBytes, undefined),
    /expected verifier/,
  );
  const seen = [];
  const approve = (previous, next, positions) => {
    assert(Object.isFrozen(next) && Object.isFrozen(next.rows));
    assert(next.rows.every(Object.isFrozen));
    assert.throws(() => reader.accept(firstBytes), /receiver busy/);
    seen.push([previous, next.revision, positions]);
    return true;
  };
  const base = reader.acceptChecked(firstBytes, approve);
  assert.deepEqual(seen, [[undefined, 7n, null]]);
  assert.throws(
    () => reader.acceptChecked(firstBytes, () => false),
    /snapshot rejected/,
  );
  assert.equal(reader.acceptChecked(firstBytes, approve), base);
  assert.deepEqual(seen.at(-1), [base, 7n, []]);
  for (const bad of [
    patch.slice(0, -1),
    full.slice(0, -1),
    codec.snapshot(2n, 8n, records),
    codec.snapshot(stream, 8n, records.slice(0, 1)),
    new Uint8Array([...patch, 0]),
  ])
    assert.throws(() => reader.acceptChecked(bad, approve));
  assert.equal(seen.length, 2);
  for (const packet of [firstBytes, patch, full]) {
    assert.throws(
      () =>
        reader.acceptChecked(packet, (prior, next) => {
          prior.rows[2].raw.fill(0);
          next.rows[2].raw.fill(0);
          throw new Error("selection changed");
        }),
      /selection changed/,
    );
    assert.equal(reader.accept(firstBytes), base);
    assert.deepEqual(base.rows, records);
  }
  const next = reader.acceptChecked(full, approve);
  assert.deepEqual(seen.at(-1), [base, 9n, null]);
  assert.equal(reader.accept(full), next);
  assert.throws(() => reader.acceptChecked(patch, approve), SnapshotMismatch);
  assert.equal(seen.length, 3);
}

assert.throws(() => mapped.receiver(-1n), RangeError);
assert.throws(
  () => mapped.receiver(stream).accept(Array.from(firstBytes)),
  RangeError,
);
const recursive = new NamedCodec(template, names, (next) => {
  assert.throws(() => nested.accept(firstBytes), RangeError);
  const row = { sku: next(), stock: next(), ready: next() };
  const bytes = next();
  if (bytes !== undefined) row.raw = bytes;
  return row;
});
const nested = recursive.receiver(stream);
assert.deepEqual(nested.accept(firstBytes).rows, records);
for (const layout of Object.values(Layout)) {
  const read = mapped.receiver(stream);
  const packet = mapped.snapshot(stream, 7n, records, layout);
  const input = Buffer.from(packet);
  assert.throws(() => read.accept(patch));
  const cached = read.accept(input);
  input.fill(0);
  assert.deepEqual(cached.rows, records);
  const calls = built;
  assert(Object.isFrozen(cached.rows));
  assert(Object.isFrozen(cached.rows[0]));
  assert.throws(() => (cached.rows[0].ready = true), TypeError);
  cached.rows[2].raw.fill(2);
  assert.deepEqual(cached.rows[2].raw, records[2].raw);
  for (const n of [0, 1, 2, 3, 5]) {
    const padded = new Uint8Array(n + packet.length + 3);
    padded.set(packet, n);
    assert.equal(read.accept(padded.subarray(n, n + packet.length)), cached);
  }
  assert.equal(built, calls);
  // Any single byte outside the revision either corrupts the packet or
  // conflicts with this revision. Never reuse the old rows in either case.
  const padded = new Uint8Array(packet.length + 5);
  const unaligned = padded.subarray(3, 3 + packet.length);
  unaligned.set(packet);
  for (let index = 0; index < packet.length; index++) {
    if (index >= 12 && index < 20) continue;
    unaligned[index] ^= 128;
    assert.throws(() => read.accept(unaligned));
    unaligned[index] ^= 128;
    assert.equal(read.accept(unaligned), cached);
  }
  for (const size of [
    packet.length - 4,
    packet.length - 3,
    packet.length - 2,
    packet.length - 1,
  ]) {
    const bad = packet.slice();
    bad[size] ^= 1;
    assert.throws(() => read.accept(bad), SnapshotMismatch);
  }
  if (typeof SharedArrayBuffer !== "undefined") {
    const shared = new Uint8Array(new SharedArrayBuffer(packet.length));
    shared.set(packet);
    assert.equal(read.accept(shared), cached);
  }
  const conflict = mapped.snapshot(
    stream,
    7n,
    [records[0], records[1], { ...records[2], raw: new Uint8Array([0, 254]) }],
    layout,
  );
  assert.throws(() => read.accept(conflict), SnapshotMismatch);
  assert.throws(
    () => read.accept(mapped.snapshot(2n, 8n, records)),
    SnapshotMismatch,
  );
  assert.throws(() => read.accept(packet.subarray(0, -1)));
  assert.equal(read.accept(packet), cached);
  const changed = read.accept(patch);
  assert.equal(changed.rows[1], cached.rows[1]);
  assert.deepEqual(changed.rows, second.rows);
  assert.throws(() => read.accept(patch), SnapshotMismatch);
  assert.throws(() => read.accept(packet), SnapshotMismatch);
  assert.throws(() => read.accept(full.subarray(0, -1)));
  const repaired = read.accept(full);
  assert.deepEqual(repaired.rows, second.rows);
  assert.equal(read.accept(full), repaired);
  assert.throws(() => repaired.refresh(full), SnapshotMismatch);
}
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

{
  const packet = codec.encode(records);
  assert.equal(codec.validateFrame(packet), records.length);
  assert.equal(codec.validateFrame(Buffer.from(packet)), records.length);
  const shared = new Uint8Array(new SharedArrayBuffer(packet.length));
  shared.set(packet);
  assert.equal(codec.validateFrame(shared), records.length);
  for (const bad of [
    new Uint8Array(0),
    [...packet],
    new DataView(packet.buffer),
    codec.snapshot(7n, 9n, records),
    codec.encode(records, Layout.Fixed),
    codec.encode(records, Layout.Columnar),
    codec.encode(records, Layout.Compact),
  ])
    assert.throws(() => codec.validateFrame(bad));
  shared[0] ^= 1;
  assert.throws(() => codec.validateFrame(shared));
}
{
  const template = encode(
    {
      id: 121,
      version: 1,
      fields: [
        { id: 1, kind: Kind.U64 },
        { id: 2, kind: Kind.I16 },
      ],
    },
    [],
  );
  const integers = new NamedCodec(template, ["count", "amount"]);
  assert.equal(integers.validateFrame(template), 0);
  const rows = Array.from({ length: 102 }, (_, i) => ({
    count: i % 2 === 0 ? 0n : 2n ** 64n - 1n,
    amount: i % 2 === 0 ? 32767 : -32768,
  }));
  const bytes = integers.encode(rows);
  assert.equal(integers.validateFrame(bytes), rows.length);
  assert.deepEqual(
    integers.prepareFrame(bytes).select([5, 4, 5]),
    integers.encode([rows[5], rows[4], rows[5]]),
  );
  for (const bad of [bytes.slice(0, -1), new Uint8Array([...bytes, 0])]) {
    new DataView(bad.buffer).setUint32(20, bad.length - template.length, true);
    assert.throws(() => integers.validateFrame(bad));
    assert.throws(() => integers.prepareFrame(bad));
  }
}
