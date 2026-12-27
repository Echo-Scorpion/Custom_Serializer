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
  const cases = [];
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
      const message = read(body);
      const decoded = now();
      const output = render(message.rows);
      const end = now();
      if (
        Number(message.revision) !== revision ||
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
