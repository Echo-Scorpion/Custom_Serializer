/** Compare request grouping separately from serializer choice. */
import { readFileSync } from "node:fs";
import { isDeepStrictEqual } from "node:util";
import { openJson } from "./json.mjs";
import { collect } from "./ranges.mjs";
import { shuffler } from "./sampling.mjs";
import { relay, framingBytes } from "./transport.mjs";
import { render } from "./view.mjs";
import { Writer, Workload } from "./protocol.mjs";

const { scenarios, routes, samples, warmups } = JSON.parse(
  readFileSync("plan.json", "utf8"),
);
const run = Number(process.argv[4]);
const shuffle = shuffler(run);
const service = relay(process.argv[2], process.argv[3]);
try {
  const cases = [];
  for (const [n, initial, width] of scenarios) {
    const ref = await service.request(Writer.JSON, Workload.OPEN, n, 0, 17);
    const { rows } = openJson(ref.body, n);
    const first = render(rows, 0);
    const last = render(rows);
    for (const [name, writer] of Object.entries(routes)) {
      cases.push({ n, initial, width, writer, name, rows, first, last });
    }
  }
  const batch = [];
  for (let index = -warmups; index < samples; index++) {
    shuffle(cases);
    for (const {
      n,
      initial,
      width,
      writer,
      name,
      rows,
      first,
      last,
    } of cases) {
      const result = await collect(service, writer, n, width, initial);
      if (
        result.firstHtml !== first ||
        result.lastHtml !== last ||
        !isDeepStrictEqual(result.rows, rows)
      )
        throw new Error("Different inventory after a grouped read");
      if (index >= 0) {
        const wire = result.bytes + result.calls * framingBytes;
        batch.push(
          [
            run,
            n,
            initial,
            width,
            name,
            index,
            result.calls,
            result.bytes,
            wire,
            result.first,
            result.viewport,
            result.total,
          ].join(","),
        );
      }
    }
  }
  process.stdout.write(batch.join("\n") + "\n");
} finally {
  await service.close();
}
