/** Independent JSON control for the exact synthetic Stock schema. */
import { streams } from "./protocol.mjs";

const decoder = new TextDecoder("utf-8", { fatal: true });
const encoder = new TextEncoder();
function valid(ok) {
  if (!ok) throw new RangeError("Invalid inventory JSON");
}
function object(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}
function unsigned(n, max = 4294967295) {
  return Number.isInteger(n) && n >= 0 && n <= max;
}
export function text(s, max) {
  return (
    typeof s === "string" &&
    s.length <= max &&
    !/[\ud800-\udfff]/u.test(s) &&
    (!/[^\x00-\x7f]/.test(s) || encoder.encode(s).length <= max)
  );
}
export function validateRow(row) {
  valid(object(row));
  const note = Object.hasOwn(row, "note");
  valid(
    Object.keys(row).length === (note ? 13 : 12) &&
      text(row.sku, 12) &&
      text(row.description, 72) &&
      text(row.bin, 12) &&
      text(row.family, 20) &&
      unsigned(row.on_hand) &&
      unsigned(row.allocated) &&
      unsigned(row.incoming) &&
      unsigned(row.unit_cents) &&
      unsigned(row.lead_days, 65535) &&
      unsigned(row.reorder_at) &&
      typeof row.active === "boolean" &&
      (row.counted_day === null || unsigned(row.counted_day)) &&
      (!note || row.note === null || text(row.note, 48)),
  );
}
function message(data, revision, stream) {
  valid(data.length <= 1 << 20);
  const parsed = JSON.parse(decoder.decode(data));
  valid(
    object(parsed) &&
      parsed.stream === stream &&
      unsigned(parsed.revision, Number.MAX_SAFE_INTEGER) &&
      parsed.revision > revision,
  );
  return parsed;
}
export function openJson(
  bytes,
  count,
  revision = -1,
  checked = true,
  stream = streams[count],
) {
  valid(unsigned(stream, Number.MAX_SAFE_INTEGER));
  const page = message(bytes, revision, stream);
  valid(
    Object.keys(page).length === 3 &&
      Array.isArray(page.rows) &&
      page.rows.length === count,
  );
  if (checked) for (const row of page.rows) validateRow(row);
  return page;
}
export function applyJson(page, bytes, checked = true) {
  const patch = message(bytes, page.revision, page.stream);
  valid(
    Object.keys(patch).length === 5 &&
      patch.base === page.revision &&
      patch.count === page.rows.length &&
      Array.isArray(patch.changes) &&
      patch.changes.length <= patch.count,
  );
  const rows = page.rows.slice();
  let prev = -1;
  for (const pair of patch.changes) {
    valid(Array.isArray(pair) && pair.length === 2);
    const [i, value] = pair;
    valid(Number.isInteger(i) && i > prev && i < rows.length);
    if (checked) validateRow(value);
    rows[i] = value;
    prev = i;
  }
  return { stream: page.stream, revision: patch.revision, rows };
}
