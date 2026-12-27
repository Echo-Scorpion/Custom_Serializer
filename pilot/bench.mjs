import { readFileSync } from "node:fs";
import { isDeepStrictEqual } from "node:util";
import { codec } from "./stock.ts";
import { relay } from "./transport.mjs";
import { openJson, applyJson } from "./json.mjs";
import { render } from "./view.mjs";

const { tasks, scenarios, routes, samples, warmups } = JSON.parse(
  readFileSync("plan.json", "utf8"),
);
const run = Number(process.argv[4]);
const service = relay(process.argv[2], process.argv[3]);
let seed = 0x70251 ^ run;
function shuffle(values) {
  for (let i = values.length - 1; i > 0; --i) {
    seed = (Math.imul(1664525, seed) + 1013904223) >>> 0;
    const j = Math.floor(((i + 1) * seed) / 4294967296);
    [values[i], values[j]] = [values[j], values[i]];
  }
}
const now = process.hrtime.bigint;
async function setup() {
  const controls = new Map();
  const cases = [
    {
      n: 0,
      task: "empty",
      changed: 0,
      writer: 0,
      name: "pipe",
      workload: 0,
      revision: 0,
    },
  ];
  for (const [n, task, changed] of scenarios) {
    if (!controls.has(n)) {
      const json = openJson((await service.request(1, 0, n, 0, 17)).body, n);
      const binary = codec.open(
        741n,
        (await service.request(2, 0, n, 0, 17)).body,
      );
      if (!isDeepStrictEqual(json.rows, binary.rows))
        throw new Error("Baseline mismatch");
      controls.set(n, { json, binary });
    }
    const { json, binary } = controls.get(n);
    const rows = json.rows.slice();
    for (let k = 1; k <= changed; k++) {
      const i = Math.floor((n * k) / changed) - 1;
      rows[i] = { ...rows[i], on_hand: rows[i].on_hand + 7 };
    }
    const html = render(rows);
    const open = task === "open" || task === "fresh";
    const patch = task === "known" || task === "discover";
    const workload = tasks.indexOf(task);
    const revision = open ? 17 : 18;
    const expectedBinary = (
      await service.request(6, workload, n, changed, revision)
    ).body;
    const expectedJson = (
      await service.request(1, workload, n, changed, revision)
    ).body;
    for (const [name, [writer, kind]] of Object.entries(routes)) {
      const checked = kind === "checked";
      let read;
      if (kind === "binary")
        read = open
          ? (body) => codec.open(741n, body)
          : (body) => binary.refresh(body);
      else
        read = patch
          ? (body) => applyJson(json, body, checked)
          : (body) => openJson(body, n, open ? -1 : 17, checked);
      cases.push({
        expected: kind === "binary" ? expectedBinary : expectedJson,
        n,
        task,
        changed,
        rows,
        html,
        read,
        writer,
        name,
        workload,
        revision,
      });
    }
  }
  return cases;
}

try {
  const cases = await setup();
  const batch = [];
  for (let index = -warmups; index < samples; index++) {
    shuffle(cases);
    for (const {
      expected,
      n,
      task,
      changed,
      rows,
      html,
      read,
      writer,
      name,
      workload,
      revision,
    } of cases) {
      const start = now();
      const { body, prepare, write, relay } = await service.request(
        writer,
        workload,
        n,
        changed,
        revision,
      );
      const received = now();
      if (writer === 0) {
        if (body.length || prepare || write)
          throw new Error("Nonempty pipe control");
        if (index >= 0)
          batch.push(
            [
              run,
              n,
              task,
              changed,
              name,
              index,
              0,
              0,
              0,
              relay,
              0,
              0,
              received - start,
            ].join(","),
          );
        continue;
      }
      const message = read(body);
      const decoded = now();
      const output = render(message.rows);
      const end = now();
      if (
        Number(message.revision) !== revision ||
        !body.equals(expected) ||
        output !== html ||
        !isDeepStrictEqual(message.rows, rows)
      ) {
        throw new Error(
          "Wrong final page for " + [n, task, changed, name, index].join("/"),
        );
      }
      if (index >= 0)
        batch.push(
          [
            run,
            n,
            task,
            changed,
            name,
            index,
            body.length,
            prepare,
            write,
            relay,
            decoded - received,
            end - decoded,
            end - start,
          ].join(","),
        );
    }
  }
  process.stdout.write(batch.join("\n") + "\n");
} finally {
  await service.close();
}
