/** Measure Node writers from rows and from already packed, aligned inputs. */
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { serialize, deserialize } from "node:v8";
import { Kind, Layout } from "custom-serializer-reference";
import { codec as stock } from "./stock.ts";
import { codec as lookup } from "./key.ts";
import { shuffler } from "./sampling.mjs";
import { validateColumns, validateRows } from "./writer_checks.mjs";

const encoder = new TextEncoder();
// Staging assumes only the known deterministic inventory fixtures. Charge
// conversions, UTF-8, tag and offset construction in every rows measurement.
function strings(fieldId, values, tags) {
  let length = 0;
  for (const value of values) length += value.length;
  const bytes = new Uint8Array(3 * length);
  const offsets = new Uint8Array(4 * (values.length + 1));
  const view = new DataView(offsets.buffer);
  let pos = 0;
  for (let i = 0; i < values.length; i++) {
    pos += encoder.encodeInto(values[i], bytes.subarray(pos)).written;
    view.setUint32((i + 1) * 4, pos, true);
  }
  const column = {
    fieldId,
    kind: Kind.Text,
    values: bytes.subarray(0, pos),
    offsets,
  };
  if (tags) column.tags = tags;
  return column;
}

function packed(shape, rows) {
  const sku = strings(
    1,
    rows.map((row) => row.sku),
  );
  if (shape === "key") return [sku];
  const n = rows.length;
  function integer(fieldId, name, width = 4) {
    const values = new Uint8Array(width * n);
    const v = new DataView(values.buffer);
    if (width === 2) {
      for (let i = 0; i < n; i++) v.setUint16(i * 2, rows[i][name], true);
    } else {
      for (let i = 0; i < n; i++) v.setUint32(i * 4, rows[i][name], true);
    }
    return { fieldId, kind: width === 2 ? Kind.U16 : Kind.U32, values };
  }
  const days = new Uint8Array(n * 4),
    view = new DataView(days.buffer);
  const active = new Uint8Array(n),
    dayTags = new Uint8Array(n),
    noteTags = new Uint8Array(n),
    notes = [];
  let count = 0;
  for (let i = 0; i < n; i++) {
    const row = rows[i];
    active[i] = +row.active;
    dayTags[i] = row.counted_day === null ? 1 : 2;
    if (dayTags[i] === 2) view.setUint32(4 * count++, row.counted_day, true);
    noteTags[i] = row.note === undefined ? 0 : row.note === null ? 1 : 2;
    if (noteTags[i] === 2) notes.push(row.note);
  }
  return [
    sku,
    strings(
      2,
      rows.map((row) => row.description),
    ),
    strings(
      3,
      rows.map((row) => row.bin),
    ),
    strings(
      4,
      rows.map((row) => row.family),
    ),
    integer(5, "on_hand"),
    integer(6, "allocated"),
    integer(7, "incoming"),
    integer(8, "unit_cents"),
    integer(9, "lead_days", 2),
    integer(10, "reorder_at"),
    { fieldId: 11, kind: Kind.Bool, values: active },
    {
      fieldId: 12,
      kind: Kind.U32,
      values: days.subarray(0, 4 * count),
      tags: dayTags,
    },
    strings(13, notes, noteTags),
  ];
}

function buffers(n, columns, convert) {
  return [
    n,
    columns.map(({ fieldId, kind, values, offsets, tags }) => [
      fieldId,
      kind,
      convert(values),
      offsets ? convert(offsets) : null,
      tags ? convert(tags) : null,
    ]),
  ];
}
function base64(view) {
  return Buffer.from(view.buffer, view.byteOffset, view.byteLength).toString(
    "base64",
  );
}

function job(shape, rows, columns, source, route, codec, frame) {
  const ready = source === "ready",
    n = rows.length;
  if (route === "js-copy") {
    assert(ready);
    return [() => new Uint8Array(frame), frame];
  }
  if (route === "js-packed") {
    return [
      ready
        ? () => codec.encodeColumns(n, columns)
        : () => {
            // DataView truncates out-of-domain integers. Check before staging.
            validateRows(shape, rows);
            return codec.encodeColumns(n, packed(shape, rows));
          },
      frame,
    ];
  }
  const checked = route.endsWith(".checked");
  if (checked) route = route.slice(0, -8);
  if (route === "js-json" || route === "js-v8") {
    const json = route === "js-json";
    const convert = json ? base64 : (value) => value;
    const write = json
      ? (data) => Buffer.from(JSON.stringify(data))
      : serialize;
    const emit = ready
      ? () => write(buffers(n, columns, convert))
      : () => write(rows);
    const action = checked
      ? () => {
          if (ready) validateColumns(shape, n, columns);
          else validateRows(shape, rows);
          return emit();
        }
      : emit;
    const payload = action();
    const decoded = json
      ? JSON.parse(payload.toString("utf8"))
      : deserialize(payload);
    if (!ready) assert.deepEqual(decoded, rows);
    else {
      const [count, parts] = decoded;
      const restore = (b) =>
        json ? new Uint8Array(Buffer.from(b, "base64")) : b;
      const rebuilt = parts.map(([fieldId, kind, b, o, t]) => ({
        fieldId,
        kind,
        values: restore(b),
        ...(o === null ? {} : { offsets: restore(o) }),
        ...(t === null ? {} : { tags: restore(t) }),
      }));
      assert.equal(count, n);
      assert.deepEqual(rebuilt, columns);
      assert.deepEqual(codec.decode(codec.encodeColumns(n, rebuilt)), rows);
    }
    return [action, payload];
  }
  assert(!ready);
  const layout = {
    "js-general": Layout.General,
    "js-compact": Layout.Compact,
    "js-columnar": Layout.Columnar,
  }[route];
  assert(layout);
  const action = () => codec.encode(rows, layout);
  const expected = action();
  assert.deepEqual(codec.decode(expected), rows);
  return [action, expected];
}

function preflight(rows, columns, codec, frame) {
  const n = rows.length;
  const [fromRows] = job(
    "stock",
    rows,
    columns,
    "rows",
    "js-json.checked",
    codec,
    frame,
  );
  const [fromColumns] = job(
    "stock",
    rows,
    columns,
    "ready",
    "js-json.checked",
    codec,
    frame,
  );
  const first = rows[0];
  for (const patch of [
    { active: 1 },
    { on_hand: -1 },
    { note: "Ω".repeat(25) },
    { extra: 1 },
  ]) {
    rows[0] = { ...first, ...patch };
    assert.throws(fromRows, RangeError);
    rows[0] = first;
  }
  const offsets = new Uint8Array(4 * (n + 1));
  const words = new DataView(offsets.buffer);
  for (let i = 1; i <= n; i++) words.setUint32(4 * i, Math.min(2, i), true);
  const invalid = columns[1].values.slice();
  invalid[0] = 255;
  for (const [i, patch] of [
    [0, { values: new TextEncoder().encode("é"), offsets }],
    [1, { values: invalid }],
    [2, { fieldId: 2 }],
    [4, { values: columns[4].values.slice(1) }],
    [10, { values: new Uint8Array(n).fill(2) }],
    [11, { tags: new Uint8Array(n) }],
    [12, { tags: new Uint8Array(n).fill(3) }],
  ]) {
    const original = columns[i];
    columns[i] = { ...original, ...patch };
    assert.throws(fromColumns, RangeError);
    columns[i] = original;
  }
}

const { javascript, scenarios, warmups, samples } = JSON.parse(
  readFileSync("plan.json", "utf8"),
);
const fixture = JSON.parse(readFileSync("column-rows.json", "utf8"));
const run = Number(process.argv[4]);
const shuffle = shuffler(run);
const workloads = [];
for (const [shape, n] of scenarios) {
  const sourceRows = fixture.slice(0, n);
  const rows =
    shape === "key" ? sourceRows.map(({ sku }) => ({ sku })) : sourceRows;
  const codec = shape === "key" ? lookup : stock;
  const frame = codec.encode(rows, Layout.Columnar);
  const columns = packed(shape, rows);
  if (shape === "stock" && n === 16) preflight(rows, columns, codec, frame);
  assert.deepEqual(codec.decode(frame), rows);
  const size = columns.reduce(
    (sum, c) =>
      sum + c.values.length + (c.offsets?.length ?? 0) + (c.tags?.length ?? 0),
    0,
  );
  for (const [source, routes] of Object.entries(javascript)) {
    for (const route of routes) {
      const [action, expected] = job(
        shape,
        rows,
        columns,
        source,
        route,
        codec,
        frame,
      );
      assert.equal(Buffer.compare(action(), expected), 0);
      const fingerprint = createHash("sha256")
        .update(expected)
        .digest()
        .readBigUInt64BE(0);
      workloads.push({
        labels: [n, shape + "." + source, route],
        action,
        expected,
        fingerprint,
        size,
      });
    }
  }
}
const output = [];
for (let sample = -warmups; sample < samples; sample++) {
  shuffle(workloads);
  for (const { labels, action, expected, fingerprint, size } of workloads) {
    const start = process.hrtime.bigint();
    const bytes = action();
    const ns = process.hrtime.bigint() - start;
    assert.equal(Buffer.compare(bytes, expected), 0);
    if (sample >= 0)
      output.push(
        [run, ...labels, sample, expected.length, fingerprint, size, ns].join(
          ",",
        ),
      );
  }
}
process.stdout.write(output.join("\n") + "\n");
