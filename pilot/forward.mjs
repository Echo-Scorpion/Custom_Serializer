/** Checked row operations, timed independently of the Python process. */
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { Layout } from "custom-serializer-reference";
import { codec as key } from "./key.ts";
import { codec as stock } from "./stock.ts";
import { validateRow } from "./json.mjs";
import { shuffler } from "./sampling.mjs";

const decoder = new TextDecoder("utf-8", { fatal: true });
const end = Buffer.from("]}"),
  comma = Buffer.from(",");

function same(actual, expected) {
  assert.equal(Buffer.compare(actual, expected), 0);
}

// Compact UTF-8 JSON. Keep a byte block and starts so that contiguous
// windows need only one payload copy, even in the JSON control.
function packed(bytes, starts, retained = bytes.length) {
  function span(first, stop) {
    return bytes.subarray(starts[first], starts[stop] - 1);
  }
  return {
    bytes,
    allocatedBytes: retained + starts.byteLength,
    pages(indices) {
      const order = indices?.slice();
      return {
        frame(first, stop) {
          return Buffer.concat([
            Buffer.from("["),
            span(first, stop),
            Buffer.from("]"),
          ]);
        },
        snapshot(stream, revision, first, stop) {
          const head = Buffer.from(
            `{"stream":${stream},"revision":${revision},"rows":[`,
          );
          if (!order) return Buffer.concat([head, span(first, stop), end]);
          const parts = [head];
          for (let i = first; i < stop; i++) {
            if (i > first) parts.push(comma);
            parts.push(span(order[i], order[i] + 1));
          }
          parts.push(end);
          return Buffer.concat(parts);
        },
      };
    },
    replaced(indices, patch) {
      if (indices.length === starts.length - 1) return patch;
      // Only a single known edit or a complete rebuild is requested.
      const i = indices[0];
      const left = starts[i],
        right = starts[i + 1] - 1;
      const data = Buffer.concat([
        bytes.subarray(0, left),
        patch.bytes,
        bytes.subarray(right),
      ]);
      const shift = patch.bytes.length - (right - left);
      const offsets = starts.slice();
      if (shift)
        for (let j = i + 1; j < offsets.length; j++) offsets[j] += shift;
      return packed(data, offsets);
    },
  };
}

const marker = Buffer.from('{"sku":');

function json(shape) {
  function encode(rows) {
    return Buffer.from(JSON.stringify(rows));
  }
  function decode(bytes) {
    const rows = JSON.parse(decoder.decode(bytes));
    if (!Array.isArray(rows)) throw new RangeError("expected rows");
    if (shape === "stock") {
      for (const row of rows) validateRow(row);
    } else {
      for (const row of rows) {
        if (
          !row ||
          typeof row.sku !== "string" ||
          Object.keys(row).length !== 1 ||
          /[\ud800-\udfff]/u.test(row.sku) ||
          Buffer.byteLength(row.sku) > 12
        )
          throw new RangeError("key fields");
      }
    }
    return rows;
  }
  // The checked records are flat and compact with SKU first. Escaped
  // quotes in a string cannot create an additional unescaped field name.
  function index(frame, count) {
    const starts = new Uint32Array(count + 1);
    let next = 0,
      n = 0;
    while ((next = frame.indexOf(marker, next)) !== -1) {
      starts[n++] = next - 1;
      next += marker.length;
    }
    if (!count || n !== count || starts[0] !== 0)
      throw new RangeError("expected compact SKU-first rows");
    starts[count] = frame.length - 1;
    return packed(frame.subarray(1, -1), starts, frame.length);
  }
  function prepare(rows) {
    return index(encode(rows), rows.length);
  }
  return {
    encode,
    decode,
    prepare,
    validate: (bytes) => decode(bytes).length,
    capture: (bytes) => {
      const data = Buffer.from(bytes);
      return index(data, decode(data).length);
    },
    snapshot: (stream, revision, rows) =>
      encode({ stream: Number(stream), revision: Number(revision), rows }),
  };
}

function binary(shape, layout) {
  const codec = shape === "key" ? key : stock;
  return {
    encode: (rows) => codec.encode(rows, layout),
    decode: (data) => codec.decode(data),
    validate: (data) => codec.validateFrame(data, layout),
    prepare: (rows) => codec.prepare(rows, layout),
    capture: (data) => codec.prepareFrame(data, layout),
    snapshot: (stream, revision, rows) =>
      codec.snapshot(stream, revision, rows, layout),
  };
}

function reject(codec, input) {
  for (const action of [codec.decode, codec.validate, codec.capture]) {
    assert.throws(
      () => action(input),
      (error) => error instanceof SyntaxError || error instanceof RangeError,
    );
  }
}

function cases({ shape, source, scatter, start, stop }, route) {
  const n = source.length;
  const codec =
    route === "js-json"
      ? json(shape)
      : binary(shape, route === "js-general" ? Layout.General : Layout.Compact);
  const frame = codec.encode(source);
  reject(codec, frame.subarray(0, -1));
  reject(codec, Buffer.concat([frame, Buffer.from("!")]));
  if (route === "js-json" && n === 16) {
    const tricky = codec.encode([
      { ...source[0], sku: '},{"sku":' },
      source[1],
    ]);
    const exact = Buffer.from(tricky.toString().replace("P-", "\\u0050-"));
    assert.notDeepEqual(exact, tricky);
    const saved = codec.capture(exact);
    const expected = Buffer.from(exact);
    exact.fill(0);
    same(saved.pages().frame(0, 2), expected);
    const bad = [{ sku: "💡".repeat(4) }, { sku: null }, { extra: 1 }];
    if (shape === "stock")
      bad.push(
        { lead_days: 65536 },
        { on_hand: true },
        { counted_day: -1 },
        { note: 1 },
        { active: 0 },
      );
    for (const change of bad)
      reject(
        codec,
        codec.encode([...source.slice(0, -1), { ...source.at(-1), ...change }]),
      );
  }
  function ordered(batch) {
    return { batch, full: batch.pages(), chosen: batch.pages(scatter) };
  }
  const prepare = () => ordered(codec.prepare(source));
  const capture = () => ordered(codec.capture(frame));
  const { batch, full, chosen } = prepare();
  const window = source.slice(start, stop);
  const scattered = scatter.map((i) => source[i]);
  const first = codec.snapshot(71n, 3n, window);
  const second = codec.snapshot(72n, 3n, scattered);
  const tasks = [
    ["encode", () => codec.encode(source), frame],
    ["decode", () => codec.decode(frame), frame],
    ["validate", () => codec.validate(frame), frame],
    ["prepare", prepare, frame],
    ["capture", capture, frame],
    ["fresh_window", () => codec.snapshot(71n, 3n, window), first],
    ["window", () => full.snapshot(71n, 3n, start, stop), first],
    ["fresh_scatter", () => codec.snapshot(72n, 3n, scattered), second],
    ["scatter", () => chosen.snapshot(72n, 3n, 0, scatter.length), second],
  ];
  if (shape === "stock") {
    const all = source.map((r) => ({ ...r, on_hand: r.on_hand + 7 }));
    const last = all.at(-1);
    const indices = source.map((_, i) => i);
    function refresh(targets, changes) {
      return batch
        .replaced(targets, codec.prepare(changes))
        .pages()
        .snapshot(73n, 4n, 0, n);
    }
    tasks.push(
      [
        "refresh_one",
        () => refresh([n - 1], [last]),
        codec.snapshot(73n, 4n, [...source.slice(0, -1), last]),
      ],
      [
        "refresh_all",
        () => refresh(indices, all),
        codec.snapshot(73n, 4n, all),
      ],
    );
  }
  return tasks.map(([task, action, payload]) => {
    const digest = createHash("sha256")
      .update(payload)
      .digest()
      .readBigUInt64BE()
      .toString();
    function verify(result) {
      if (task === "validate") assert.equal(result, n);
      else if (task === "decode") assert.deepEqual(result, source);
      else if (task === "prepare" || task === "capture") {
        same(result.full.frame(0, n), frame);
        same(result.chosen.snapshot(72n, 3n, 0, scatter.length), second);
        return result.batch.allocatedBytes;
      } else {
        same(result, payload);
        if (task.startsWith("refresh")) same(full.frame(0, n), frame);
      }
      return 0;
    }
    return {
      labels: [n, shape + "." + task, route],
      action,
      verify,
      digest,
      bytes: payload.length,
    };
  });
}

const { routes, samples, warmups } = JSON.parse(
  readFileSync("plan.json", "utf8"),
);
const fixtures = JSON.parse(readFileSync("fixture.json", "utf8"));
const run = Number(process.argv[4]);
const shuffle = shuffler(run);
const workloads = fixtures.flatMap((data) =>
  routes.filter((r) => r.startsWith("js-")).flatMap((r) => cases(data, r)),
);
const output = [];
for (let sample = -warmups; sample < samples; sample++) {
  shuffle(workloads);
  for (const { labels, action, verify, digest, bytes } of workloads) {
    const start = process.hrtime.bigint();
    const result = action();
    const ns = process.hrtime.bigint() - start;
    const retained = verify(result);
    if (sample >= 0)
      output.push(
        [run, ...labels, sample, bytes, digest, retained, ns].join(","),
      );
  }
}
process.stdout.write(output.join("\n") + "\n");
