/** Independent checks for the two fixed synthetic writer schemas only. */
import { isUtf8 } from "node:buffer";
import { text, validateRow } from "./json.mjs";

const TEXT = 12,
  U32 = 3,
  U16 = 2,
  BOOL = 11;
const kinds = [
  TEXT,
  TEXT,
  TEXT,
  TEXT,
  U32,
  U32,
  U32,
  U32,
  U16,
  U32,
  BOOL,
  U32,
  TEXT,
];
const widths = [12, 72, 12, 20, 4, 4, 4, 4, 2, 4, 1, 4, 48];

function requireValid(ok) {
  if (!ok) throw new RangeError("invalid synthetic input");
}

function count(n, width) {
  requireValid(
    Number.isInteger(n) && n >= 0 && n <= 100000 && n * width <= 1000000,
  );
}

export function validateRows(shape, rows) {
  const key = shape === "key";
  requireValid(Array.isArray(rows));
  count(rows.length, key ? 1 : kinds.length);
  for (const row of rows) {
    if (key)
      requireValid(
        row &&
          typeof row === "object" &&
          !Array.isArray(row) &&
          Object.keys(row).length === 1 &&
          Object.hasOwn(row, "sku") &&
          text(row.sku, 12),
      );
    else validateRow(row);
  }
}

export function validateColumns(shape, n, columns) {
  const width = shape === "key" ? 1 : kinds.length;
  count(n, width);
  requireValid(Array.isArray(columns) && columns.length === width);
  for (let i = 0; i < width; i++) {
    const { fieldId, kind, values, offsets, tags } = columns[i];
    requireValid(
      fieldId === i + 1 && kind === kinds[i] && values instanceof Uint8Array,
    );
    let present = n;
    if (tags !== undefined) {
      requireValid(tags instanceof Uint8Array && tags.length === n);
      present = 0;
      for (let j = 0; j < n; j++) {
        const tag = tags[j];
        if (tag === 2) present++;
        else
          requireValid(
            (fieldId >= 12 && tag === 1) || (fieldId === 13 && tag === 0),
          );
      }
    }
    const limit = widths[i];
    if (kind !== TEXT) {
      requireValid(offsets === undefined && values.length === present * limit);
      if (kind === BOOL)
        for (let j = 0; j < values.length; j++) requireValid(values[j] <= 1);
      continue;
    }
    requireValid(
      offsets instanceof Uint8Array &&
        offsets.length === 4 * (present + 1) &&
        values.length <= present * limit &&
        isUtf8(values),
    );
    const ends = new DataView(
      offsets.buffer,
      offsets.byteOffset,
      offsets.byteLength,
    );
    requireValid(ends.getUint32(0, true) === 0);
    let start = 0;
    for (let j = 1; j <= present; j++) {
      const end = ends.getUint32(4 * j, true);
      requireValid(
        end >= start &&
          end - start <= limit &&
          end <= values.length &&
          (end === values.length || (values[end] & 0xc0) !== 0x80),
      );
      start = end;
    }
    requireValid(start === values.length);
  }
}

export function validateRefresh(stream, base, n, revision, rows, edits) {
  requireValid(
    Number.isSafeInteger(stream) &&
      stream >= 0 &&
      Number.isSafeInteger(revision) &&
      revision >= 0,
  );
  if (edits === null) return validateRows("stock", rows);
  count(n, kinds.length);
  requireValid(Number.isSafeInteger(base) && base >= 0 && base < revision);
  requireValid(Array.isArray(edits) && edits.length <= n);
  let last = -1;
  for (const pair of edits) {
    requireValid(Array.isArray(pair) && pair.length === 2);
    const [index, value] = pair;
    requireValid(Number.isInteger(index) && index > last && index < n);
    validateRow(value);
    last = index;
  }
}
