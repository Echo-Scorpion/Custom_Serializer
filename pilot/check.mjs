import assert from "node:assert/strict";
import { isDeepStrictEqual } from "node:util";
import { relay } from "./transport.mjs";
import { applyJson, openJson } from "./json.mjs";
import { codec } from "./stock.ts";
import { Writer, Workload, streams } from "./protocol.mjs";

const service = relay(process.argv[2], process.argv[3]);
try {
  for (const count of [1, 16, 200]) {
    const request = (
      writer,
      mode = Workload.OPEN,
      changed = 0,
      revision = 17,
    ) => service.request(writer, mode, count, changed, revision);
    const initial = openJson((await request(Writer.JSON)).body, count);
    const other = streams[count === 1 ? 16 : 1];
    const wrong = { ...initial, stream: other };
    assert.throws(() => openJson(Buffer.from(JSON.stringify(wrong)), count));
    for (const writer of [
      Writer.GENERAL,
      Writer.FIXED,
      Writer.COMPACT,
      Writer.COLUMNAR,
      Writer.PORTABLE,
    ]) {
      const { body } = await request(writer);
      assert.throws(() => codec.open(BigInt(other), body));
      const start = codec.open(BigInt(streams[count]), body);
      assert.deepEqual(start.rows, initial.rows);
      const delta = await request(writer, Workload.KNOWN, 1, 18);
      const updated = start.refresh(delta.body);
      const reference = applyJson(
        initial,
        (await request(Writer.JSON, Workload.KNOWN, 1, 18)).body,
      );
      assert.deepEqual(updated.rows, reference.rows);
      assert.equal(updated.revision, 18n);
      assert.equal(
        updated.rows.at(-1).on_hand,
        initial.rows.at(-1).on_hand + 7,
      );
      assert.throws(() => updated.refresh(delta.body));
      const missed = await request(writer, Workload.KNOWN, 1, 19);
      assert.throws(() => start.refresh(missed.body));
      assert.throws(() => start.refresh(delta.body.subarray(0, -1)));
      assert.deepEqual(start.rows, initial.rows);
      const full = await request(writer, Workload.FULL, 1, 19);
      const recovered = start.refresh(full.body);
      assert.equal(recovered.revision, 19n);
      assert(isDeepStrictEqual(recovered.rows, updated.rows));
    }
  }
} finally {
  await service.close();
}
console.log(
  "All layouts and JSON agreed across Python, Rust and JavaScript including replay, missed update and recovery",
);
