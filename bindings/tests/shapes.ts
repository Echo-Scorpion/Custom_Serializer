// Compile against the declarations produced from the actual Rust record.
import type { ColumnInput } from "custom-serializer-reference";
import { codec, type Row } from "./entry.ts";
import { codec as line } from "./line.ts";

declare const data: Uint8Array;
const rows: Row[] = codec.decode(data);
const count: number = codec.validateFrame(data);
const columns: readonly ColumnInput[] = [
  { fieldId: 1, kind: 12, values: data, offsets: data },
];
const fromColumns: Uint8Array = codec.encodeColumns(count, columns);
// @ts-expect-error Packed columns have no row field names.
codec.encodeColumns(count, rows);
const badColumn = {
  fieldId: 1,
  kind: 12,
  values: data,
  offsets: new Uint32Array(4),
};
// @ts-expect-error Offsets are little-endian bytes.
codec.encodeColumns(count, [badColumn]);
const compact = codec.prepare(rows, 4);
const relayed = codec.prepareFrame(data, 4);
const compactCount: number = codec.validateFrame(data, 4);
compact.pages().frame(0, compactCount);
relayed.select([0]);
// @ts-expect-error The layout must be a numeric identifier.
codec.prepare(rows, "Compact");
// @ts-expect-error A complete frame must use a byte view.
codec.validateFrame(rows);
const retained = codec.receiver(1n).accept(data);
const guarded = codec.receiver(1n);
guarded.acceptChecked(data, (old, next, positions) => {
  const previous: bigint | undefined = old?.revision;
  const replacements: readonly number[] | null = positions;
  const exact: bigint = next.rows[0].count;
  // @ts-expect-error Proposed records are read-only.
  next.rows[0].count = 0n;
  // @ts-expect-error Replacement positions are read-only.
  if (positions) positions[0] = 0;
  return previous === undefined || next.revision >= previous;
});
// @ts-expect-error Only a synchronous boolean can approve a page.
guarded.acceptChecked(data, async () => true);
// @ts-expect-error An explicit verifier is required.
guarded.acceptChecked(data);

codec.encode(retained.rows);
// @ts-expect-error Reused rows are read-only.
retained.rows[0].count = 1n;
const pages = codec.prepare(rows).pages();
const buffer = new Uint8Array(pages.snapshotByteLength(0, rows.length));
const packet: Uint8Array = pages.snapshotInto(buffer, 1n, 2n, 0, rows.length);
pages.frameInto(packet, 0, rows.length);
// @ts-expect-error A destination is a byte view.
pages.frameInto([], 0, 0);
const row = rows[0];
const signed: bigint = row.count;
const optional: string | null | undefined = row.note;
const nullable: boolean | null = row.checked;
codec.encode([{ ...row, count: signed, checked: nullable }]);
if (optional !== undefined) codec.encode([{ ...row, note: optional }]);
// @ts-expect-error Precision would be lost using number.
codec.encode([{ ...row, price: 12 }]);
// @ts-expect-error A nullable field is still required.
codec.encode([{ ...row, checked: undefined }]);
// @ts-expect-error Optional means absent, null or a string.
codec.encode([{ ...row, note: undefined }]);
// @ts-expect-error A snapshot revision is an exact unsigned 64-bit value.
codec.snapshot(1n, 5, rows);
// @ts-expect-error This name is not in the Rust schema.
codec.encode([{ ...row, stockk: 3 }]);

const item = { "part.no": "0001", cost: null, posted: false, serial: 2n };
line.encode([item, { ...item, cost: 0.5 }]);
// @ts-expect-error An explicitly nullable property cannot be omitted.
line.encode([{ "part.no": "0001", posted: false, serial: 2n }]);
