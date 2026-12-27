/** Read the same version of a known selection, one authorized range at a time. */
import { codec } from "./stock.ts";
import { Workload, Writer, streams, rangeBase } from "./protocol.mjs";
import { openJson } from "./json.mjs";
import { render } from "./view.mjs";

const now = process.hrtime.bigint;

export async function collect(service, writer, count, width, initial = width) {
  if (
    !Number.isInteger(count) ||
    !Object.hasOwn(streams, count) ||
    !Number.isInteger(width) ||
    width < 1 ||
    width > count ||
    !Number.isInteger(initial) ||
    initial < 1 ||
    initial > count
  )
    throw new RangeError("Invalid range plan");
  const revision = 17;
  const began = now();
  const rows = [];
  let first, viewport, firstHtml;
  let bytes = 0,
    calls = 0;
  for (let start = 0; start < count; ) {
    const size = Math.min(start === 0 ? initial : width, count - start);
    const expected = rangeBase + (start << 8) + size;
    const { body } = await service.request(
      writer,
      Workload.RANGE,
      size,
      start,
      revision,
    );
    const page =
      writer === Writer.GENERAL
        ? codec.open(BigInt(expected), body)
        : openJson(body, size, -1, true, expected);
    if (page.rows.length !== size || Number(page.revision) !== revision)
      throw new RangeError("Unexpected inventory chunk");
    bytes += body.length;
    calls++;
    for (const row of page.rows) rows.push(row);
    if (start === 0) first = now() - began;
    if (viewport === undefined && rows.length >= Math.min(16, count)) {
      firstHtml = render(rows, 0);
      viewport = now() - began;
    }
    start += size;
  }
  // No partially loaded page escapes when a later range fails.
  const lastHtml = count > 16 ? render(rows) : firstHtml;
  const total = now() - began;
  return { rows, firstHtml, lastHtml, first, viewport, total, bytes, calls };
}
