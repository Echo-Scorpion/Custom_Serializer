/** Portable CSF1 reference codec. No runtime dependencies. */
export const Layout = {
  General: 1,
  Fixed: 2,
  Columnar: 3,
  Compact: 4,
} as const;
export const Kind = {
  U8: 1,
  U16: 2,
  U32: 3,
  U64: 4,
  I8: 5,
  I16: 6,
  I32: 7,
  I64: 8,
  F32: 9,
  F64: 10,
  Bool: 11,
  Text: 12,
  Bytes: 13,
} as const;
export const Mode = { Required: 0, Nullable: 1, Optional: 2 } as const;

export interface Field {
  id: number;
  kind: number;
  mode?: number;
  maxLen?: number;
  tag?: number;
}
/** Dense present values in little-endian byte order. Supply byte offsets
 * for text and bytes. Tags 0, 1 and 2 mean absent, null and value. */
export interface ColumnInput {
  readonly fieldId: number;
  readonly kind: number;
  readonly values: Uint8Array;
  readonly offsets?: Uint8Array;
  readonly tags?: Uint8Array;
}
export interface Schema {
  id: number;
  version: number;
  fields: readonly Field[];
}
export type Cell = string | Uint8Array | boolean | bigint | number | null;
export type Row = Record<number, Cell>;
export interface Snapshot<T extends object = Row> {
  stream: bigint;
  revision: bigint;
  rows: readonly T[];
}

export interface Checkpoint {
  readonly stream: bigint;
  readonly revision: bigint;
  readonly count: number;
}

/** Treat rows as immutable. Unchanged records are shared across revisions. */
export interface NamedSnapshot<T extends object> extends Readonly<Snapshot<T>> {
  readonly checkpoint: Checkpoint;
  refresh(message: Uint8Array): NamedSnapshot<T>;
}

/** A single authorized stream. Atomic acceptance also recognizes a repeat
 * of the last complete packet, until the stream advances. */
export interface SnapshotReceiver<T extends object> {
  accept(message: Uint8Array): NamedSnapshot<Readonly<T>>;
}

/** The proposed page is frozen. A null position list denotes a full page.
 * A repeat and an empty delta both have zero positions. Check the revision
 * to distinguish them. Only synchronous, explicit approval advances state. */
export type SnapshotVerifier<T extends object> = (
  previous: NamedSnapshot<Readonly<T>> | undefined,
  candidate: NamedSnapshot<Readonly<T>>,
  positions: readonly number[] | null,
) => boolean;

export interface CheckedSnapshotReceiver<
  T extends object,
> extends SnapshotReceiver<T> {
  acceptChecked(
    message: Uint8Array,
    verify: SnapshotVerifier<T>,
  ): NamedSnapshot<Readonly<T>>;
}

const noReplacements: readonly number[] = Object.freeze([]);

/** The stream or revision does not match this receiver's current page. */
export class SnapshotMismatch extends RangeError {}

const sizes = [0, 1, 2, 4, 8, 1, 2, 4, 8, 4, 8, 1];
const integerLimit = [0, 256, 65536, 4294967296, 0, 128, 32768, 2147483648];
const maxBytes = 64 * 1024 * 1024;
const maxValue = 8 * 1024 * 1024;
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const encoder = new TextEncoder();

function check(ok: unknown, reason = "invalid frame"): asserts ok {
  if (!ok) throw new RangeError(reason);
}
function uint(v: number, max: number = 0xffffffff, min = 0) {
  check(Number.isInteger(v) && v >= min && v <= max, "integer range");
}
function u64(v: bigint) {
  check(
    typeof v === "bigint" && v >= 0n && v < 1n << 64n,
    "unsigned 64-bit integer",
  );
}
function size(f: Field): number {
  if (f.kind <= 11) return sizes[f.kind];
  check(f.maxLen, "unbounded fixed field");
  return 4 + f.maxLen;
}
function minimum(f: Field, layout: number) {
  if (
    f.mode ||
    (layout === Layout.Compact && f.kind !== Kind.F32 && f.kind !== Kind.F64)
  )
    return 1;
  return f.kind >= Kind.Text ? 4 : size(f);
}
function counts(s: Schema, n: number) {
  uint(n, 100000);
  check(n * s.fields.length <= 1_000_000, "cell limit");
}
function limits(s: Schema, n: number, layout: number) {
  uint(layout, 4, 1);
  uint(s.id, 0xffffffff, 1);
  uint(s.version, 0xffffffff, 1);
  uint(s.fields.length, 1024, 1);
  counts(s, n);
  let prev = 0,
    width = 0;
  for (const f of s.fields) {
    uint(f.id, 65535, prev + 1);
    uint(f.kind, 13, 1);
    uint(f.mode ?? 0, 2);
    uint(f.maxLen ?? 0, f.kind <= 11 ? 0 : 0xffffffff);
    uint(f.tag ?? 0);
    if (layout === 2) width += size(f) + (f.mode ? 1 : 0);
    prev = f.id;
  }
  check(n * width + 24 + s.fields.length * 12 <= maxBytes, "fixed byte limit");
  return n * width;
}
function view(b: Uint8Array) {
  return new DataView(b.buffer, b.byteOffset, b.length);
}

// Keep the browser module synchronous. Use Node's native typed-array comparison
// when a real Node runtime exposes it, without depending on a global Buffer shim.
type CompareBytes = (a: Uint8Array, b: Uint8Array) => number;
const runtime = (
  globalThis as {
    process?: {
      release?: { name?: string };
      getBuiltinModule?: (id: "node:buffer") =>
        | {
            Buffer?: { compare?: CompareBytes };
            isUtf8?: (value: Uint8Array) => boolean;
          }
        | undefined;
    };
  }
).process;
const nodeBuffer =
  runtime?.release?.name === "node" &&
  typeof runtime.getBuiltinModule === "function"
    ? runtime.getBuiltinModule("node:buffer")
    : undefined;
const compareBytes = nodeBuffer?.Buffer?.compare;
const validUtf8 = nodeBuffer?.isUtf8;

function samePacket(a: Uint8Array, b: Uint8Array): boolean {
  const end = a.length;
  if (end !== b.length) return false;
  if (typeof compareBytes === "function") return compareBytes(a, b) === 0;
  // DataView accepts unaligned slices. XOR then OR checks all 32 bytes
  // without interpreting any float bits (including signed zero).
  const x = view(a),
    y = view(b);
  let i = 0;
  for (; i + 32 <= end; i += 32) {
    if (
      (x.getUint32(i, true) ^ y.getUint32(i, true)) |
      (x.getUint32(i + 4, true) ^ y.getUint32(i + 4, true)) |
      (x.getUint32(i + 8, true) ^ y.getUint32(i + 8, true)) |
      (x.getUint32(i + 12, true) ^ y.getUint32(i + 12, true)) |
      (x.getUint32(i + 16, true) ^ y.getUint32(i + 16, true)) |
      (x.getUint32(i + 20, true) ^ y.getUint32(i + 20, true)) |
      (x.getUint32(i + 24, true) ^ y.getUint32(i + 24, true)) |
      (x.getUint32(i + 28, true) ^ y.getUint32(i + 28, true))
    )
      return false;
  }
  for (; i + 4 <= end; i += 4)
    if (x.getUint32(i, true) !== y.getUint32(i, true)) return false;
  for (; i < end; i++) if (a[i] !== b[i]) return false;
  return true;
}

function freezeRow(row: Record<string, Cell>, byteKeys: readonly string[]) {
  // Freezing a dictionary does not protect its typed array contents. Keep
  // the checked bytes private and expose a fresh copy on each field read.
  for (const name of byteKeys) {
    const value = row[name];
    if (value instanceof Uint8Array) {
      const kept = new Uint8Array(value);
      Object.defineProperty(row, name, {
        enumerable: true,
        get: () => kept.slice(),
      });
    }
  }
  Object.freeze(row);
}

function checkSize(f: Field, n: number) {
  check(n <= maxValue && (!f.maxLen || n <= f.maxLen), "value length");
}
function present(tag: number, mode: number) {
  if (tag === 1 || (tag === 0 && mode === Mode.Optional)) return false;
  check(tag === 2, "presence");
  return true;
}

// RFC 3629 section 4. At most 72 source bytes, so the final call has
// at most 72 UTF-16 code units. U+FEFF is an ordinary character here.
function shortText(b: Uint8Array, i: number, end: number): string | undefined {
  const out: number[] = [];
  while (i < end) {
    const a = b[i++];
    let value = a;
    if (a >= 0x80) {
      if (a < 0xc2 || a > 0xf4 || i >= end) return undefined;
      const d = b[i++];
      if ((d & 0xc0) !== 0x80) return undefined;
      if (a <= 0xdf) value = ((a & 31) << 6) | (d & 63);
      else {
        // Exclude overlong forms, surrogate code points and values above U+10FFFF.
        if (
          i >= end ||
          (a === 0xe0 && d < 0xa0) ||
          (a === 0xed && d >= 0xa0) ||
          (a === 0xf0 && d < 0x90) ||
          (a === 0xf4 && d >= 0x90)
        )
          return undefined;
        const e = b[i++];
        if ((e & 0xc0) !== 0x80) return undefined;
        value = ((a & 15) << 12) | ((d & 63) << 6) | (e & 63);
        if (a >= 0xf0) {
          if (i >= end) return undefined;
          const f = b[i++];
          if ((f & 0xc0) !== 0x80) return undefined;
          value = (value << 6) | (f & 63);
        }
      }
    }
    if (value < 0x10000) out.push(value);
    else {
      const point = value - 0x10000;
      out.push(0xd800 + (point >> 10), 0xdc00 + (point & 1023));
    }
  }
  return String.fromCharCode(...out);
}

class Reader {
  b: Uint8Array;
  dv: DataView;
  at: number;
  readonly limit: number;
  constructor(b: Uint8Array, start = 0, limit = b.length, dv = view(b)) {
    this.b = b;
    this.dv = dv;
    this.at = start;
    this.limit = limit;
  }
  skip(n: number) {
    const pos = this.at;
    check(n >= 0 && this.at + n <= this.limit, "truncated input");
    this.at += n;
    return pos;
  }
  take(n: number) {
    const pos = this.skip(n);
    return this.b.subarray(pos, pos + n);
  }
  end() {
    check(this.at === this.limit, "trailing bytes");
  }
  byte() {
    return this.dv.getUint8(this.skip(1));
  }
  short() {
    return this.dv.getUint16(this.skip(2), true);
  }
  word() {
    return this.dv.getUint32(this.skip(4), true);
  }
  wide() {
    return this.dv.getBigUint64(this.skip(8), true);
  }
  small() {
    const first = this.byte();
    if (first < 128) return first;
    let n = first & 127;
    for (let shift = 7; shift <= 28; shift += 7) {
      const b = this.byte();
      check(shift !== 28 || b <= 15, "varint overflow");
      n |= (b & 127) << shift;
      if (b < 128) {
        check(b !== 0, "overlong varint");
        return n >>> 0;
      }
    }
    throw new RangeError("varint");
  }
  // Forwarding needs the very same width and canonicality checks, but
  // no BigInt arithmetic. Its caller ignores the value.
  variable(materialize = true) {
    const first = this.byte();
    if (first < 128) return materialize ? BigInt(first) : 0n;
    let n = materialize ? BigInt(first & 127) : 0n;
    for (let i = 1; i < 10; i++) {
      const b = this.byte();
      check(i !== 9 || b <= 1, "varint overflow");
      if (materialize) n |= BigInt(b & 127) << BigInt(7 * i);
      if (b < 128) {
        check(b !== 0, "overlong varint");
        return n;
      }
    }
    throw new RangeError("varint");
  }
  ascii(start: number, end: number): boolean {
    // For small slices the head and tail words cover every byte,
    // including overlapping positions. Never load outside this string.
    const d = this.dv,
      n = end - start;
    if (n < 4)
      return (
        n === 0 ||
        (this.b[start] | this.b[start + (n >> 1)] | this.b[end - 1]) < 128
      );
    if (n <= 8)
      return (
        ((d.getUint32(start, true) | d.getUint32(end - 4, true)) &
          0x80808080) ===
        0
      );
    if (n <= 16)
      return (
        ((d.getUint32(start, true) |
          d.getUint32(start + 4, true) |
          d.getUint32(end - 8, true) |
          d.getUint32(end - 4, true)) &
          0x80808080) ===
        0
      );
    let i = start,
      mask = 0;
    for (; i + 4 <= end; i += 4) mask |= this.dv.getUint32(i, true);
    for (; i < end; ++i) mask |= this.b[i];
    return (mask & 0x80808080) === 0;
  }
  // Short ASCII keys and codes need no per-string view or decoder call.
  // Check all non-ASCII input against the same fatal UTF-8 rules.
  text(n: number): string {
    const p = this.skip(n),
      end = p + n;
    const b = this.b;
    if (n <= 80 && this.ascii(p, end)) {
      let s = "";
      let i = p;
      for (; i + 8 <= end; i += 8)
        s += String.fromCharCode(
          b[i],
          b[i + 1],
          b[i + 2],
          b[i + 3],
          b[i + 4],
          b[i + 5],
          b[i + 6],
          b[i + 7],
        );
      // Avoid a chain of short-lived strings for the last 0–7 bytes.
      switch (end - i) {
        case 1:
          return s + String.fromCharCode(b[i]);
        case 2:
          return s + String.fromCharCode(b[i], b[i + 1]);
        case 3:
          return s + String.fromCharCode(b[i], b[i + 1], b[i + 2]);
        case 4:
          return s + String.fromCharCode(b[i], b[i + 1], b[i + 2], b[i + 3]);
        case 5:
          return (
            s +
            String.fromCharCode(b[i], b[i + 1], b[i + 2], b[i + 3], b[i + 4])
          );
        case 6:
          return (
            s +
            String.fromCharCode(
              b[i],
              b[i + 1],
              b[i + 2],
              b[i + 3],
              b[i + 4],
              b[i + 5],
            )
          );
        case 7:
          return (
            s +
            String.fromCharCode(
              b[i],
              b[i + 1],
              b[i + 2],
              b[i + 3],
              b[i + 4],
              b[i + 5],
              b[i + 6],
            )
          );
        default:
          return s;
      }
    }
    if (n <= 72) {
      const value = shortText(b, p, end);
      if (value !== undefined) return value;
      // Let the host's fatal decoder report its original error and code.
    }
    return utf8.decode(b.subarray(p, end));
  }
  content(f: Field, n: number): Cell {
    checkSize(f, n);
    return f.kind === Kind.Text ? this.text(n) : new Uint8Array(this.take(n));
  }

  // For forwarding, verify text in place when possible and skip the
  // materialization of byte arrays. Both layouts honor the same bounds.
  checkContent(f: Field, at: number, size: number) {
    const end = at + size;
    checkSize(f, size);
    check(end <= this.limit, "truncated input");
    if (f.kind === Kind.Text && (size > 48 || !this.ascii(at, end))) {
      const value = this.b.subarray(at, end);
      if (typeof validUtf8 === "function")
        check(validUtf8(value), "invalid UTF-8");
      else utf8.decode(value);
    }
    return end;
  }
  smallInteger(k: number) {
    const n = this.small();
    check(n < integerLimit[k > 4 ? k - 4 : k], "integer range");
    return n;
  }
  checkCompact(fields: readonly Field[], n: number, offsets?: Uint32Array) {
    if (offsets) offsets[0] = this.at;
    for (let i = 0; i < n; i++) {
      for (const f of fields) {
        if (f.mode && !present(this.byte(), f.mode)) continue;
        const k = f.kind;
        if (k >= Kind.Text) {
          const size = this.small();
          this.at = this.checkContent(f, this.at, size);
        } else if (k <= Kind.I64) {
          if (sizes[k] < 8) this.smallInteger(k);
          else this.variable(false);
        } else this.scalar(k, this.skip(sizes[k]));
      }
      if (offsets) offsets[i + 1] = this.at;
    }
    this.end();
  }
  // Check the complete General payload in place. Every integer bit pattern
  // is valid. DataView bounds all loads and each row end is checked as well.
  checkRows(
    fields: readonly Field[],
    n: number,
    plan: NamedPlan,
    layout: number,
    offsets?: Uint32Array,
  ) {
    if (layout === Layout.Compact) return this.checkCompact(fields, n, offsets);
    if (plan.integers) {
      // The minimum is exact for required integers, and every bit pattern is valid.
      check(
        this.at + n * plan.minimum === this.limit,
        "integer payload length",
      );
      if (offsets) {
        for (let i = 0; i <= n; i++) offsets[i] = this.at + i * plan.minimum;
      }
      this.at = this.limit;
      return;
    }
    const dv = this.dv;
    let at = this.at;
    if (offsets) offsets[0] = at;
    for (let i = 0; i < n; i++) {
      for (let j = 0; j < fields.length; j++) {
        const f = fields[j];
        if (f.mode && !present(dv.getUint8(at++), f.mode)) continue;
        const k = f.kind;
        if (k >= Kind.Text) {
          const size = dv.getUint32(at, true);
          at = this.checkContent(f, at + 4, size);
        } else {
          if (k > Kind.I64) this.scalar(k, at);
          at += sizes[k];
        }
      }
      check(at <= this.limit, "truncated input");
      if (offsets) offsets[i + 1] = at;
    }
    this.at = at;
    this.end();
  }
  value(f: Field, layout: number): Cell {
    const k = f.kind;
    if (k >= 12) {
      const n = layout === 4 ? this.small() : this.word();
      return this.content(f, n);
    }
    if (k <= 8 && layout === 4) {
      if (sizes[k] < 8) {
        const n = this.smallInteger(k);
        return k <= 4 ? n : (n >>> 1) ^ -(n & 1);
      }
      const encoded = this.variable();
      return k === Kind.U64 ? encoded : (encoded >> 1n) ^ -(encoded & 1n);
    }
    return this.scalar(k, this.skip(sizes[k]));
  }
  scalar(k: number, at: number): Cell {
    switch (k) {
      case 1:
        return this.dv.getUint8(at);
      case 2:
        return this.dv.getUint16(at, true);
      case 3:
        return this.dv.getUint32(at, true);
      case 4:
        return this.dv.getBigUint64(at, true);
      case 5:
        return this.dv.getInt8(at);
      case 6:
        return this.dv.getInt16(at, true);
      case 7:
        return this.dv.getInt32(at, true);
      case 8:
        return this.dv.getBigInt64(at, true);
      case 9:
      case 10: {
        const v =
          k === 9 ? this.dv.getFloat32(at, true) : this.dv.getFloat64(at, true);
        check(Number.isFinite(v), "nonfinite");
        return v;
      }
      case 11: {
        const val = this.dv.getUint8(at);
        check(val < 2, "boolean");
        return val === 1;
      }
      default:
        throw new RangeError("kind");
    }
  }
  // Only the whole General frame uses this path. Its DataView ends at the
  // frame boundary, so each scalar load checks the complete read itself.
  // Columns and fixed slots also need their own inner bounds.
  general(f: Field): Cell | undefined {
    if (f.mode) {
      const tag = this.dv.getUint8(this.at++);
      if (!present(tag, f.mode)) return tag === 1 ? null : undefined;
    }
    const k = f.kind,
      at = this.at;
    if (k >= Kind.Text) {
      this.at += 4;
      return this.content(f, this.dv.getUint32(at, true));
    }
    this.at += sizes[k];
    return this.scalar(k, at);
  }
  cell(f: Field, layout: number): Cell | undefined {
    const tag = f.mode ? this.byte() : 2;
    check(tag === 1 || tag === 2 || (tag === 0 && f.mode === 2), "presence");
    if (layout !== Layout.Fixed)
      return tag === 2 ? this.value(f, layout) : tag === 1 ? null : undefined;
    const stop = this.at + size(f);
    check(stop <= this.limit, "truncated slot");
    // Fixed text and byte lengths are bounded by the checked field maxLen.
    // All other kinds have a known width. Absent slots are entirely padding.
    const result =
      tag === 2 ? this.value(f, layout) : tag === 1 ? null : undefined;
    check(this.at <= stop, "slot length");
    while (this.at + 4 <= stop) {
      check(this.dv.getUint32(this.at, true) === 0, "padding");
      this.at += 4;
    }
    while (this.at < stop) check(this.b[this.at++] === 0, "padding");
    return result;
  }
}

/** Load a trusted, zero-row General frame distributed with the application. */
export function schemaFromTemplate(template: Uint8Array): Schema {
  const r = new Reader(frameInput(template, false, 24 + 1024 * 12));
  check(
    r.word() === 0x31465343 && r.byte() === Layout.General && r.byte() === 0,
    "schema template",
  );
  const count = r.short();
  uint(count, 1024, 1);
  const id = r.word(),
    version = r.word();
  check(r.word() === 0 && r.word() === 0, "nonempty template");
  const fields: Field[] = [];
  for (let i = 0; i < count; i++) {
    fields.push({
      id: r.short(),
      kind: r.byte(),
      mode: r.byte(),
      maxLen: r.word(),
      tag: r.word(),
    });
  }
  r.end();
  const schema = { id, version, fields };
  limits(schema, 0, Layout.General);
  return schema;
}

/** Read a complete frame. 64-bit integers use bigint. */
export function decode(s: Schema, input: Uint8Array): Row[] {
  return decodeRows(s, new Reader(frameInput(input, false)));
}

interface NextCell {
  (): Cell | undefined;
  u32(): Cell | undefined;
  i32(): Cell | undefined;
  f64(): Cell | undefined;
  bool(): Cell | undefined;
  text(): Cell | undefined;
}
type BuildRow<T> = (next: NextCell) => T;
interface NamedPlan {
  template: DataView;
  header: Uint8Array;
  keys: ReadonlySet<string>;
  hint: number;
  minimum: number;
  integers: boolean;
  build?: BuildRow<object> | undefined;
}

// Each General read is bounded by the exact frame DataView. Keep the
// common scalar call sites distinct so the engine can inline their loads.
// Consume a cell only after all of its checks (including presence) succeed.
function plannedGeneral(
  s: Schema,
  body: Reader,
  n: number,
  build: BuildRow<object>,
) {
  const fields = s.fields;
  let index = -1;
  const next = () => {
    const i = index;
    index = -1;
    check(i >= 0 && i < fields.length, "extra cell");
    const value = body.general(fields[i]);
    index = i + 1;
    return value;
  };
  function start(i: number, kind: number) {
    index = -1;
    const field = fields[i];
    check(i >= 0 && i < fields.length && field.kind === kind, "field kind");
    if (!field.mode) return 2;
    const tag = body.dv.getUint8(body.at++);
    present(tag, field.mode);
    return tag;
  }
  next.u32 = () => {
    const i = index,
      tag = start(i, Kind.U32);
    const v =
      tag === 2
        ? body.dv.getUint32(body.at, true)
        : tag === 1
          ? null
          : undefined;
    if (tag === 2) body.at += 4;
    index = i + 1;
    return v;
  };
  next.i32 = () => {
    const i = index,
      tag = start(i, Kind.I32);
    const v =
      tag === 2
        ? body.dv.getInt32(body.at, true)
        : tag === 1
          ? null
          : undefined;
    if (tag === 2) body.at += 4;
    index = i + 1;
    return v;
  };
  next.f64 = () => {
    const i = index,
      tag = start(i, Kind.F64);
    let v: number | null | undefined;
    if (tag === 2) {
      v = body.dv.getFloat64(body.at, true);
      check(Number.isFinite(v), "nonfinite");
      body.at += 8;
    } else if (tag === 1) v = null;
    index = i + 1;
    return v;
  };
  next.bool = () => {
    const i = index,
      tag = start(i, Kind.Bool);
    let v: boolean | null | undefined;
    if (tag === 2) {
      const b = body.dv.getUint8(body.at++);
      check(b <= 1, "boolean");
      v = b === 1;
    } else if (tag === 1) v = null;
    index = i + 1;
    return v;
  };
  next.text = () => {
    const i = index,
      tag = start(i, Kind.Text);
    let v: string | null | undefined;
    if (tag === 2) {
      const length = body.dv.getUint32(body.at, true);
      checkSize(fields[i], length);
      body.at += 4;
      v = body.text(length);
    } else if (tag === 1) v = null;
    index = i + 1;
    return v;
  };
  const rows = new Array<Record<string, Cell>>(n);
  try {
    for (let i = 0; i < n; i++) {
      index = 0;
      rows[i] = build(next) as Record<string, Cell>;
      check(index === fields.length, "incomplete row");
    }
  } finally {
    index = -1;
  }
  body.end();
  return rows;
}

function plannedRows(
  s: Schema,
  body: Reader,
  n: number,
  build: BuildRow<object>,
  layout: number,
  cols: Reader[],
) {
  const rows = new Array<Record<string, Cell>>(n);
  const fields = s.fields;
  let index = -1;
  const next = () => {
    const i = index;
    index = -1;
    check(i >= 0 && i < fields.length, "extra cell");
    const value = (cols[i] ?? body).cell(fields[i], layout);
    index = i + 1;
    return value;
  };
  function read(kind: number) {
    if (fields[index]?.kind !== kind) {
      index = -1;
      throw new RangeError("field kind");
    }
    return next();
  }
  next.u32 = () => read(Kind.U32);
  next.i32 = () => read(Kind.I32);
  next.f64 = () => read(Kind.F64);
  next.bool = () => read(Kind.Bool);
  next.text = () => read(Kind.Text);
  try {
    for (let i = 0; i < n; i++) {
      index = 0;
      rows[i] = build(next) as Record<string, Cell>;
      check(index === fields.length, "incomplete row");
    }
  } finally {
    index = -1;
  }
  body.end();
  for (const col of cols) col.end();
  return rows;
}

function frameBody(s: Schema, r: Reader, plan?: NamedPlan) {
  // Nested frames share the envelope's bounded view. Descriptor offsets
  // are relative to this frame, even for an unaligned input.
  const start = r.at;
  check(r.limit <= maxBytes, "byte limit");
  check(r.word() === 0x31465343, "magic");
  const layout = r.byte();
  check(
    r.byte() === 0 &&
      r.short() === s.fields.length &&
      r.word() === s.id &&
      r.word() === s.version,
    "schema",
  );
  const n = r.word(),
    len = r.word();
  if (plan && layout === Layout.General) {
    counts(s, n);
    const end = plan.template.byteLength;
    check(
      start + end + len === r.limit && len >= n * plan.minimum,
      "frame length",
    );
    for (let offset = 24; offset < end; offset += 4) {
      check(
        r.dv.getUint32(start + offset, true) ===
          plan.template.getUint32(offset, true),
        "descriptor",
      );
    }
    r.at = start + end;
  } else {
    const fixedSize = limits(s, n, layout);
    if (layout === Layout.Fixed)
      check(len === fixedSize, "fixed payload length");
    for (const f of s.fields) {
      check(
        r.short() === f.id &&
          r.byte() === f.kind &&
          r.byte() === (f.mode ?? 0) &&
          r.word() === (f.maxLen ?? 0) &&
          r.word() === (f.tag ?? 0),
        "descriptor",
      );
    }
    check(
      len >= n * s.fields.reduce((sum, f) => sum + minimum(f, layout), 0),
      "cell count",
    );
  }
  check(r.at + len === r.limit, "frame length");
  return { body: r, layout, n };
}

function decodeRows(
  s: Schema,
  reader: Reader,
  names?: readonly string[],
  plan?: NamedPlan,
): Record<string, Cell>[] {
  const { body, layout, n } = frameBody(s, reader, plan);
  if (n === 0 && layout === Layout.General) {
    body.end();
    return [];
  }
  if (plan?.build && layout === Layout.General)
    return plannedGeneral(s, body, n, plan.build);
  const cols: Reader[] = [];
  if (layout === 3) {
    const offsets = Array.from({ length: s.fields.length + 1 }, () =>
      body.word(),
    );
    check(
      offsets[0] === 0 && offsets.at(-1) === body.limit - body.at,
      "column offsets",
    );
    s.fields.forEach((f, i) => {
      const span = offsets[i + 1] - offsets[i];
      const required = n * minimum(f, layout);
      check(span >= required, "short column");
      if (!f.mode && f.kind <= Kind.Bool)
        check(span === required, "column length");
      const start = body.skip(span);
      cols.push(new Reader(body.b, start, start + span, body.dv));
    });
    body.end();
  }
  if (plan?.build) return plannedRows(s, body, n, plan.build, layout, cols);
  const rows: Record<string, Cell>[] = [];
  for (let j = 0; j < n; j++) {
    const row: Record<string, Cell> = {};
    for (let i = 0; i < s.fields.length; i++) {
      const f = s.fields[i];
      const v = (cols[i] ?? body).cell(f, layout);
      if (v !== undefined) row[names ? names[i] : f.id] = v;
    }
    rows.push(row);
  }
  body.end();
  for (const col of cols) col.end();
  return rows;
}

// Lengths are bounded by maxValue, which always fits in four varint bytes.
function lengthWidth(n: number) {
  return n < 128 ? 1 : n < 16384 ? 2 : n < 2097152 ? 3 : 4;
}

// The caller reserves three bytes per code unit. Reject isolated
// surrogates instead of substituting a replacement character.
function writeShortText(out: Uint8Array, start: number, input: string) {
  let end = start;
  for (let i = 0; i < input.length; i++) {
    const c = input.charCodeAt(i);
    if (c < 128) out[end++] = c;
    else if (c < 2048) {
      out[end++] = 0xc0 | (c >> 6);
      out[end++] = 0x80 | (c & 63);
    } else if (c < 0xd800 || c > 0xdfff) {
      out[end++] = 0xe0 | (c >> 12);
      out[end++] = 0x80 | ((c >> 6) & 63);
      out[end++] = 0x80 | (c & 63);
    } else {
      const low = input.charCodeAt(++i);
      check(
        c < 0xdc00 && low >= 0xdc00 && low < 0xe000,
        "valid Unicode required",
      );
      const scalar = 0x10000 + ((c - 0xd800) << 10) + (low - 0xdc00);
      out[end++] = 0xf0 | (scalar >> 18);
      out[end++] = 0x80 | ((scalar >> 12) & 63);
      out[end++] = 0x80 | ((scalar >> 6) & 63);
      out[end++] = 0x80 | (scalar & 63);
    }
  }
  return end - start;
}

class Writer {
  b = new Uint8Array(512);
  dv = view(this.b);
  pos = 0;
  reserve(n: number) {
    const start = this.pos,
      end = start + n;
    check(n >= 0 && end <= maxBytes, "byte limit");
    this.ensure(end);
    this.pos = end;
    return start;
  }
  ensure(end: number) {
    if (end > this.b.length) {
      const next = new Uint8Array(
        Math.min(maxBytes, Math.max(this.b.length * 2, end)),
      );
      next.set(this.b);
      this.b = next;
      this.dv = view(next);
    }
  }
  byte(v: number) {
    const at = this.reserve(1);
    this.b[at] = v;
  }
  short(v: number) {
    const at = this.reserve(2);
    this.dv.setUint16(at, v, true);
  }
  word(v: number) {
    const at = this.reserve(4);
    this.dv.setUint32(at, v, true);
  }
  wide(v: bigint) {
    u64(v);
    const at = this.reserve(8);
    this.dv.setBigUint64(at, v, true);
  }
  small(n: number) {
    while (n >= 128) {
      this.byte((n & 127) | 128);
      n >>>= 7;
    }
    this.byte(n);
  }
  variable(n: bigint) {
    if (n <= 0xffffffffn) return this.small(Number(n));
    while (n >= 128n) {
      this.byte(Number(n & 127n) | 128);
      n >>= 7n;
    }
    this.byte(Number(n));
  }
  integer(k: number, v: Cell, layout: number) {
    const width = sizes[k],
      signed = k > 4;
    if (width === 8) {
      check(typeof v === "bigint", "64-bit values require bigint");
      const limit = signed ? 1n << 63n : 1n << 64n;
      check(v >= (signed ? -limit : 0n) && v < limit, "integer range");
      if (layout === Layout.Compact) {
        this.variable(!signed ? v : v < 0n ? -2n * v - 1n : 2n * v);
      } else {
        const at = this.reserve(8);
        this.dv.setBigUint64(at, v, true);
      }
      return;
    }
    check(typeof v === "number" && Number.isInteger(v), "integer");
    check(
      v >= (signed ? -integerLimit[k] : 0) && v < integerLimit[k],
      "integer range",
    );
    if (layout === Layout.Compact)
      return this.small(signed ? ((v << 1) ^ (v >> 31)) >>> 0 : v);
    const at = this.reserve(width);
    if (width === 1) this.dv.setUint8(at, v);
    else if (width === 2) this.dv.setUint16(at, v, true);
    else this.dv.setUint32(at, v, true);
  }
  text(f: Field, input: string, layout: number) {
    // UTF-16 length bounds the UTF-8 length from below. The Compact
    // prefix may grow when a non-ASCII value crosses a varint boundary.
    const n = input.length;
    checkSize(f, n);
    const start = this.pos;
    const compact = layout === Layout.Compact;
    const width = compact ? lengthWidth(n) : 4;
    const at = start + width;
    const capacity = Math.min(
      3 * n,
      f.maxLen || maxValue,
      maxValue,
      maxBytes - at,
    );
    check(capacity >= n, "byte limit");
    let length: number;
    if (n <= 96 && at + 3 * n <= maxBytes) {
      // At most 288 bytes of private scratch. Publish only the checked
      // length, leaving the unused bytes zero for Fixed padding.
      this.ensure(at + 3 * n);
      length = writeShortText(this.b, at, input);
      check(length <= capacity, "value length");
    } else {
      check(!/[\ud800-\udfff]/u.test(input), "valid Unicode required");
      this.ensure(at + capacity);
      const { read, written } = encoder.encodeInto(
        input,
        this.b.subarray(at, at + capacity),
      );
      check(read === n, "value length");
      length = written;
    }
    this.pos = at + length;
    if (!compact) {
      this.dv.setUint32(start, length, true);
      return;
    }
    const count = lengthWidth(length);
    if (count > width) {
      this.reserve(count - width);
      this.b.copyWithin(start + count, at, at + length);
    }
    let i = start;
    while (length >= 128) {
      this.b[i++] = (length & 127) | 128;
      length >>>= 7;
    }
    this.b[i] = length;
  }
  value(f: Field, v: Cell, layout: number) {
    const k = f.kind;
    if (k <= 8) {
      this.integer(k, v, layout);
      return;
    }
    if (k <= 10) {
      check(typeof v === "number" && Number.isFinite(v), "float required");
      const at = this.reserve(sizes[k]);
      if (k === 9) {
        check(Number.isFinite(Math.fround(v)), "f32 overflow");
        this.dv.setFloat32(at, v, true);
      } else this.dv.setFloat64(at, v, true);
      return;
    }
    if (k === 11) {
      check(typeof v === "boolean", "boolean required");
      this.byte(+v);
      return;
    }
    if (k === Kind.Text) {
      check(typeof v === "string", "text required");
      return this.text(f, v, layout);
    }
    check(v instanceof Uint8Array, "bytes required");
    const bytes = frameInput(
      v,
      false,
      Math.min(maxValue, f.maxLen || maxValue),
    );
    if (layout === Layout.Compact) this.small(bytes.length);
    else this.word(bytes.length);
    const start = this.reserve(bytes.length);
    this.b.set(bytes, start);
  }
  cell(f: Field, row: object, layout: number, key: string | number) {
    const present = Object.hasOwn(row, key);
    const v = present ? (row as Record<string, Cell>)[key] : undefined;
    const tag = !present ? 0 : v === null ? 1 : 2;
    check(
      tag === 2 || (tag === 1 && f.mode) || (tag === 0 && f.mode === 2),
      "presence",
    );
    if (f.mode) this.byte(tag);
    const at = this.pos;
    if (tag === 2) {
      check(v !== undefined, "explicit undefined");
      this.value(f, v, layout);
    }
    if (layout === 2) this.reserve(size(f) - (this.pos - at));
  }
}

/** Encode objects keyed by stable numeric field ID. */
export function encode(
  s: Schema,
  rows: readonly Row[],
  layout: number = Layout.General,
): Uint8Array {
  // Copy caller-owned descriptors once so a record getter cannot change
  // the body layout after the header or bounds have been checked.
  const { id, version, fields } = s;
  const count = fields.length;
  uint(count, 1024, 1);
  const captured = new Array<Field>(count);
  for (let i = 0; i < count; i++) {
    const f = fields[i];
    captured[i] = {
      id: f.id,
      kind: f.kind,
      mode: f.mode ?? 0,
      maxLen: f.maxLen ?? 0,
      tag: f.tag ?? 0,
    };
  }
  return encodeRows({ id, version, fields: captured }, rows, layout);
}

function encodeRows(
  s: Schema,
  source: readonly object[],
  layout: number,
  names?: readonly string[],
  w = new Writer(),
  plan?: NamedPlan,
  offsets?: Uint32Array,
): Uint8Array {
  check(Array.isArray(source), "row array required");
  const n = source.length;
  let sizeHint = 0;
  if (plan && layout !== Layout.Fixed) {
    uint(layout, 4, 1);
    counts(s, n);
    if (layout !== Layout.Compact) sizeHint = n * plan.minimum;
  } else sizeHint = limits(s, n, layout);
  if (offsets) check(offsets.length === n + 1, "row count");
  // A getter may resize the caller's array. Capture references by index
  // after applying the count limits, before checking any of their keys.
  const rows = new Array<object>(n);
  for (let i = 0; i < n; i++) rows[i] = source[i];
  const ids = plan?.keys ?? new Set(s.fields.map((f) => String(f.id)));
  for (const row of rows) {
    check(
      typeof row === "object" && row !== null && !Array.isArray(row),
      "row",
    );
    const keys = Reflect.ownKeys(row);
    for (let i = 0; i < keys.length; i++) {
      const id = keys[i];
      if (!(names && names[i] === id))
        check(typeof id === "string" && ids.has(id), "extra field");
    }
  }
  const header = w.pos;
  if (plan) {
    const estimate = header + plan.header.length + sizeHint;
    check(estimate <= maxBytes, "byte limit");
    // Speculate on typical rows only up to 4 MiB. Grow on demand
    // for larger values. The estimate is never an acceptance limit.
    const hint = header + plan.header.length + rows.length * plan.hint;
    w.ensure(Math.max(estimate, Math.min(4 * 1024 * 1024, hint)));
    w.reserve(plan.header.length);
    w.b.set(plan.header, header);
    w.b[header + 4] = layout;
    w.dv.setUint32(header + 16, rows.length, true);
  } else {
    w.word(0x31465343);
    w.byte(layout);
    w.byte(0);
    w.short(s.fields.length);
    w.word(s.id);
    w.word(s.version);
    w.word(rows.length);
    w.word(0);
    for (const f of s.fields) {
      w.short(f.id);
      w.byte(f.kind);
      w.byte(f.mode ?? 0);
      w.word(f.maxLen ?? 0);
      w.word(f.tag ?? 0);
    }
  }
  const start = w.pos;
  if (layout === 3) {
    w.reserve(4 * (s.fields.length + 1));
    const base = w.pos;
    for (const [i, f] of s.fields.entries()) {
      for (const row of rows) w.cell(f, row, layout, names ? names[i] : f.id);
      w.dv.setUint32(start + 4 * (i + 1), w.pos - base, true);
    }
  } else {
    let at = 0;
    if (offsets) offsets[0] = start;
    for (const row of rows) {
      for (let i = 0; i < s.fields.length; i++) {
        const f = s.fields[i];
        w.cell(f, row, layout, names ? names[i] : f.id);
      }
      if (offsets) offsets[++at] = w.pos;
    }
  }
  w.dv.setUint32(header + 20, w.pos - start, true);
  return w.b.length === w.pos ? w.b : w.b.slice(0, w.pos);
}

/** Return a new snapshot. Objects for unchanged rows are shared. */
export function applyDelta(
  schema: Schema,
  snapshot: Snapshot,
  bytes: Uint8Array,
): Snapshot {
  return readDelta(schema, snapshot, frameInput(bytes, false)).snapshot;
}

// Peek at CSD1 without allocating a second DataView. The reader
// still checks the complete envelope and embedded frame.
function isDelta(input: Uint8Array) {
  return (
    input.length >= 4 &&
    input[0] === 0x43 &&
    input[1] === 0x53 &&
    input[2] === 0x44 &&
    input[3] === 0x31
  );
}

function readDelta<T extends object>(
  schema: Schema,
  snapshot: Snapshot<T>,
  bytes: Uint8Array,
  names?: readonly string[],
  plan?: NamedPlan,
  retained = false,
): { snapshot: Snapshot<T>; indices: number[]; changes: T[] } {
  check(bytes.length <= maxBytes, "byte limit");
  const r = new Reader(bytes);
  check(r.word() === 0x31445343, "delta magic");
  const stream = r.wide(),
    base = r.wide(),
    revision = r.wide(),
    count = r.word(),
    n = r.word();
  if (
    stream !== snapshot.stream ||
    snapshot.revision !== base ||
    revision <= base ||
    count !== snapshot.rows.length
  ) {
    throw new SnapshotMismatch("incompatible delta");
  }
  check(n <= count, "delta count");
  if (plan) counts(schema, count);
  else limits(schema, count, 1);
  check(n * 4 + 24 <= r.limit - r.at, "delta length");
  const indices: number[] = new Array(n);
  for (let i = 0; i < n; i++) {
    const index = r.dv.getUint32(r.at, true);
    r.at += 4;
    check(index < count && (i === 0 || index > indices[i - 1]), "delta index");
    indices[i] = index;
  }
  check(
    r.limit - r.at >= 24 &&
      bytes[r.at + 4] === 1 &&
      r.dv.getUint32(r.at + 16, true) === n,
    "delta layout",
  );
  const changes = decodeRows(schema, r, names, plan) as T[];
  // Only the receiver owns a frozen row array. Strictly increasing
  // positions covering the whole page must be exactly 0 through count-1.
  if (retained && (n === 0 || n === count)) {
    const rows = n === 0 ? snapshot.rows : changes;
    return { snapshot: { stream, revision, rows }, indices, changes };
  }
  // Copy sparse updates once. Frozen arrays have a slow slice path in V8.
  const rows = retained ? [...snapshot.rows] : snapshot.rows.slice();
  for (let i = 0; i < n; i++) rows[indices[i]] = changes[i];
  return { snapshot: { stream, revision, rows }, indices, changes };
}

// Include legacy Object properties even on hosts that disable them.
const reservedNames = new Set([
  "",
  "__proto__",
  "prototype",
  "constructor",
  "toString",
  "toLocaleString",
  "valueOf",
  "hasOwnProperty",
  "isPrototypeOf",
  "propertyIsEnumerable",
  "__defineGetter__",
  "__defineSetter__",
  "__lookupGetter__",
  "__lookupSetter__",
]);

/** A bounded order of authorized rows. End offsets are exclusive. */
export interface PreparedPages {
  readonly length: number;
  frameByteLength(start: number, stop: number): number;
  snapshotByteLength(start: number, stop: number): number;
  /** Return a view of the written prefix. The caller owns the destination. */
  frameInto(destination: Uint8Array, start: number, stop: number): Uint8Array;
  snapshotInto(
    destination: Uint8Array,
    stream: bigint,
    revision: bigint,
    start: number,
    stop: number,
  ): Uint8Array;
  frame(start: number, stop: number): Uint8Array;
  snapshot(
    stream: bigint,
    revision: bigint,
    start: number,
    stop: number,
  ): Uint8Array;
}

/** Immutable General or Compact records. Assign a new stream if membership, order or authority changes. */
export interface PreparedBatch {
  readonly length: number;
  /** Data and offset capacities, including shared allocations, excluding JS object overhead. */
  readonly allocatedBytes: number;
  select(positions: readonly number[]): Uint8Array;
  snapshot(
    stream: bigint,
    revision: bigint,
    positions: readonly number[],
  ): Uint8Array;
  pages(positions?: readonly number[]): PreparedPages;
  replaced(positions: readonly number[], patch: PreparedBatch): PreparedBatch;
  /** Only a General batch can supply a delta's replacement rows. */
  changes(
    base: Checkpoint,
    revision: bigint,
    positions: readonly number[],
    sourcePositions?: readonly number[],
  ): Uint8Array;
}

const captureKey = Symbol();

// Read each index exactly once into private, bounded storage. Repetition is
// allowed in a source order. Destination indices must strictly increase.
function orderOf(
  schema: Schema,
  input: readonly number[],
  limit: number,
  sorted = false,
) {
  check(Array.isArray(input), "position array required");
  const size = input.length;
  counts(schema, size);
  if (sorted) uint(size, limit);
  const order = new Uint32Array(size);
  let min = 0;
  for (let j = 0; j < size; j++) {
    const i = input[j];
    uint(i, limit - 1, min);
    order[j] = i;
    if (sorted) min = i + 1;
  }
  return order;
}

function destination(value: Uint8Array) {
  check(
    value instanceof Uint8Array && ArrayBuffer.isView(value),
    "expected Uint8Array",
  );
  return value;
}

// Invoke the intrinsic typed-array getters. A subclass may override the
// public properties. Never hand its methods references to prepared storage.
const typedArray = Object.getPrototypeOf(Uint8Array.prototype);
function outputPrefix(target: Uint8Array, length: number): Uint8Array {
  check(
    Reflect.get(typedArray, "byteLength", target) >= length,
    "short destination",
  );
  return new Uint8Array(
    Reflect.get(typedArray, "buffer", target),
    Reflect.get(typedArray, "byteOffset", target),
    length,
  );
}

// A validation-only call can borrow an ordinary buffer synchronously.
// Build a plain view so subclasses cannot change bounds or methods. A
// shared input needs its own copy to keep one stable view during the check.
function rowLayout(layout: number) {
  check(layout === Layout.General || layout === Layout.Compact, "row layout");
}

// The intrinsic getters ignore subclass overrides and own properties.
const tagOf = Object.getOwnPropertyDescriptor(
  typedArray,
  Symbol.toStringTag,
)!.get!;
const sizeOf = Object.getOwnPropertyDescriptor(typedArray, "byteLength")!.get!;
const viewBuffer = Object.getOwnPropertyDescriptor(typedArray, "buffer")!.get!;
const offsetOf = Object.getOwnPropertyDescriptor(
  typedArray,
  "byteOffset",
)!.get!;
const arrayBufferByteLength = Object.getOwnPropertyDescriptor(
  ArrayBuffer.prototype,
  "byteLength",
)!.get!;

function frameInput(frame: Uint8Array, retain: boolean, limit = maxBytes) {
  check(frame instanceof Uint8Array, "expected byte array");
  return byteView(frame, retain, limit);
}

function byteView(frame: Uint8Array, retain: boolean, limit: number) {
  check(
    // A prototype walk could invoke a getter between column checks.
    ArrayBuffer.isView(frame) && tagOf.call(frame) === "Uint8Array",
    "expected byte array",
  );
  const length = sizeOf.call(frame);
  check(length <= limit, "byte limit");
  const buffer = viewBuffer.call(frame);
  // Fix the observed length even on a growable shared backing store.
  const bytes = new Uint8Array(buffer, offsetOf.call(frame), length);
  if (retain) return new Uint8Array(bytes);
  try {
    arrayBufferByteLength.call(buffer);
  } catch {
    return new Uint8Array(bytes);
  }
  return bytes;
}

// Read each caller property once. Accessors on later columns can change
// earlier buffers, so finish all user callbacks before checking their bytes.
function columnSources(s: Schema, columns: readonly ColumnInput[]) {
  check(
    Array.isArray(columns) && columns.length === s.fields.length,
    "column count",
  );
  const sources = [];
  for (let i = 0; i < s.fields.length; i++) {
    const column = columns[i],
      f = s.fields[i];
    check(
      column !== null && typeof column === "object" && !Array.isArray(column),
      "column",
    );
    for (const k of Reflect.ownKeys(column))
      check(
        k === "fieldId" ||
          k === "kind" ||
          k === "values" ||
          k === "offsets" ||
          k === "tags",
        "column property",
      );
    check(
      Object.hasOwn(column, "fieldId") &&
        Object.hasOwn(column, "kind") &&
        Object.hasOwn(column, "values") &&
        column.fieldId === f.id &&
        column.kind === f.kind,
      "column schema",
    );
    const hasOffsets = Object.hasOwn(column, "offsets"),
      hasTags = Object.hasOwn(column, "tags"),
      values = column.values,
      offsets = hasOffsets ? column.offsets : undefined,
      tags = hasTags ? column.tags : undefined;
    check(!hasOffsets || offsets !== undefined, "column offsets");
    check(!hasTags || tags !== undefined, "column tags");
    sources.push({ values, offsets, tags });
  }
  return sources;
}

function checkScalars(kind: number, data: Uint8Array) {
  if (kind === Kind.Bool) {
    for (let p = 0; p < data.length; p++) check(data[p] <= 1, "boolean");
  } else if (kind === Kind.F64) {
    const dv = view(data);
    for (let p = 0; p < data.length; p += 8)
      check(Number.isFinite(dv.getFloat64(p, true)), "nonfinite");
  } else if (kind === Kind.F32) {
    const dv = view(data);
    for (let p = 0; p < data.length; p += 4)
      check(Number.isFinite(dv.getFloat32(p, true)), "nonfinite");
  }
}

function columnEnds(
  f: Field,
  values: Uint8Array,
  offsets: Uint8Array | undefined,
  n: number,
) {
  check(offsets !== undefined, "column offsets");
  const words = byteView(offsets, false, 4 * (n + 1));
  check(words.length === 4 * (n + 1), "column offsets");
  const ends = view(words);
  check(
    ends.getUint32(0, true) === 0 &&
      ends.getUint32(4 * n, true) === values.length,
    "column ends",
  );
  // A valid concatenation can only be split at code point boundaries.
  // Browsers use the existing bounded per-value check instead.
  const text = f.kind === Kind.Text;
  const scan =
    text && typeof validUtf8 !== "function" ? new Reader(values) : undefined;
  if (text && typeof validUtf8 === "function")
    check(validUtf8(values), "invalid UTF-8");
  for (let i = 1, start = 0; i <= n; i++) {
    const end = ends.getUint32(i * 4, true);
    check(start <= end && end <= values.length, "column offset");
    if (scan) scan.checkContent(f, start, end - start);
    else {
      checkSize(f, end - start);
      if (text && end < values.length)
        check((values[end] & 0xc0) !== 0x80, "text boundary");
    }
    start = end;
  }
  return ends;
}

function encodeColumns(
  s: Schema,
  header: Uint8Array,
  n: number,
  source: readonly ColumnInput[],
): Uint8Array {
  counts(s, n);
  const inputs = columnSources(s, source);
  const table = header.length,
    base = table + 4 * (s.fields.length + 1);
  let length = base;
  const checked = [];
  for (let i = 0; i < inputs.length; i++) {
    const f = s.fields[i],
      input = inputs[i];
    const tags =
      input.tags === undefined ? undefined : byteView(input.tags, false, n);
    let count = n;
    if (tags) {
      check(tags.length === n, "tag count");
      count = 0;
      for (let j = 0; j < n; j++) {
        const tag = tags[j];
        if (tag === 2) count++;
        else
          check(
            (tag === 1 && f.mode) || (tag === 0 && f.mode === Mode.Optional),
            "presence",
          );
      }
    }
    if (f.mode) length += n;
    const variable = f.kind >= Kind.Text;
    if (variable) length += 4 * count;
    const width = sizes[f.kind] ?? 0;
    const capacity = variable
      ? Math.min(
          maxBytes - length,
          count * Math.min(f.maxLen || maxValue, maxValue),
        )
      : width * count;
    check(capacity >= 0 && length + capacity <= maxBytes, "byte limit");
    const values = byteView(input.values, false, capacity);
    let ends;
    if (variable) ends = columnEnds(f, values, input.offsets, count);
    else {
      check(
        input.offsets === undefined && values.length === capacity,
        "scalar count",
      );
      checkScalars(f.kind, values);
    }
    length += values.length;
    checked.push({ values, ends, tags, width, tagged: !!f.mode });
  }
  const out = new Uint8Array(length),
    dv = view(out);
  out.set(header);
  out[4] = Layout.Columnar;
  dv.setUint32(16, n, true);
  dv.setUint32(20, length - table, true);
  let pos = base;
  for (let i = 0; i < checked.length; i++) {
    const { values, ends, tags, width, tagged } = checked[i];
    if (!ends && !tagged) {
      out.set(values, pos);
      pos += values.length;
    } else {
      let offset = 0,
        next = 4;
      for (let row = 0; row < n; row++) {
        if (tagged) {
          const tag = tags ? tags[row] : 2;
          out[pos++] = tag;
          if (tag !== 2) continue;
        }
        let size = width;
        if (ends) {
          size = ends.getUint32(next, true) - offset;
          next += 4;
          dv.setUint32(pos, size, true);
          pos += 4;
        }
        if (size <= 16) {
          for (let j = 0; j < size; j++) out[pos + j] = values[offset + j];
        } else out.set(values.subarray(offset, offset + size), pos);
        offset += size;
        pos += size;
      }
    }
    dv.setUint32(table + 4 * (i + 1), pos - base, true);
  }
  check(pos === length, "column byte count");
  return out;
}

const snapshotPrefix = 20;
function snapshotHeader(stream: bigint, revision: bigint) {
  u64(stream);
  u64(revision);
  const bytes = new Uint8Array(snapshotPrefix),
    dv = view(bytes);
  dv.setUint32(0, 0x31535343, true);
  dv.setBigUint64(4, stream, true);
  dv.setBigUint64(12, revision, true);
  return bytes;
}

// A prepared batch retains one dense allocation. For small changes, keep
// the newest row at each touched index, in index order, independently owned.
// No reference to a prior batch or the patch allocation is retained.
const editRows = 64;
const editBytes = 64 * 1024;
type Edits = { rows: ReadonlyMap<number, Uint8Array>; bytes: number };

class PreparedRecords implements PreparedBatch {
  readonly #schema: Schema;
  readonly #bytes: Uint8Array;
  readonly #offsets: Uint32Array;
  readonly #edits: Edits | undefined;
  readonly #size: number;
  readonly length: number;

  constructor(
    key: symbol,
    schema: Schema,
    bytes: Uint8Array,
    offsets: Uint32Array,
    size = bytes.length,
    edits?: Edits,
  ) {
    check(key === captureKey, "use codec.prepare");
    this.#schema = schema;
    this.#bytes = bytes;
    this.#offsets = offsets;
    this.#size = size;
    this.#edits = edits;
    this.length = offsets.length - 1;
    Object.freeze(this);
  }

  get allocatedBytes() {
    return (
      this.#bytes.buffer.byteLength +
      this.#offsets.byteLength +
      (this.#edits?.bytes ?? 0)
    );
  }

  #rowLength(i: number) {
    return (
      this.#edits?.rows.get(i)?.length ??
      this.#offsets[i + 1] - this.#offsets[i]
    );
  }

  #spans(
    start: number,
    stop: number,
    dense: (lo: number, hi: number) => void,
    changed: (bytes: Uint8Array) => void,
  ) {
    if (this.#edits) {
      for (const [i, bytes] of this.#edits.rows) {
        if (i >= stop) break;
        if (i < start) continue;
        if (i > start) dense(start, i);
        changed(bytes);
        start = i + 1;
      }
    }
    if (start < stop) dense(start, stop);
  }

  #length(
    order: Uint32Array | undefined,
    start: number,
    stop: number,
    h: number,
  ) {
    uint(start, order?.length ?? this.length);
    uint(stop, order?.length ?? this.length, start);
    const offsets = this.#offsets;
    let n = 0;
    const edits = this.#edits?.rows;
    if (order) {
      if (edits)
        for (let j = start; j < stop; j++) n += this.#rowLength(order[j]);
      else
        for (let j = start; j < stop; j++) {
          const i = order[j];
          n += offsets[i + 1] - offsets[i];
        }
    } else {
      n = offsets[stop] - offsets[start];
      if (edits)
        for (const [i, row] of edits) {
          if (i >= stop) break;
          if (i >= start) n += row.length - (offsets[i + 1] - offsets[i]);
        }
    }
    const total = h + offsets[0] + n;
    check(total <= maxBytes, "byte limit");
    return total;
  }

  #write(
    order: Uint32Array | undefined,
    start: number,
    stop: number,
    prefix?: Uint8Array,
    target?: Uint8Array,
  ) {
    const offsets = this.#offsets,
      src = this.#bytes,
      edits = this.#edits?.rows,
      h = prefix?.length ?? 0;
    const total = this.#length(order, start, stop, h);
    const n = total - h - offsets[0];
    const out = target ? outputPrefix(target, total) : new Uint8Array(total);
    if (prefix) out.set(prefix);
    out.set(src.subarray(0, offsets[0]), h);
    const dv = view(out);
    dv.setUint32(h + 16, stop - start, true);
    dv.setUint32(h + 20, n, true);
    let at = h + offsets[0];
    if (!order) {
      if (!edits) out.set(src.subarray(offsets[start], offsets[stop]), at);
      else {
        const put = (bytes: Uint8Array) => {
          out.set(bytes, at);
          at += bytes.length;
        };
        this.#spans(
          start,
          stop,
          (lo, hi) => put(src.subarray(offsets[lo], offsets[hi])),
          put,
        );
      }
    } else
      for (let j = start; j < stop; ) {
        const first = order[j++];
        const changed = edits?.get(first);
        if (changed) {
          out.set(changed, at);
          at += changed.length;
          continue;
        }
        let end = first + 1;
        while (j < stop && order[j] === end && !edits?.has(end)) {
          j++;
          end++;
        }
        out.set(src.subarray(offsets[first], offsets[end]), at);
        at += offsets[end] - offsets[first];
      }
    return out;
  }

  select(positions: readonly number[]) {
    const order = orderOf(this.#schema, positions, this.length);
    return this.#write(order, 0, order.length);
  }

  snapshot(stream: bigint, revision: bigint, positions: readonly number[]) {
    const prefix = snapshotHeader(stream, revision);
    const order = orderOf(this.#schema, positions, this.length);
    return this.#write(order, 0, order.length, prefix);
  }

  pages(positions?: readonly number[]): PreparedPages {
    const order =
      positions === undefined
        ? undefined
        : orderOf(this.#schema, positions, this.length);
    return Object.freeze({
      length: order?.length ?? this.length,
      frameByteLength: (start: number, stop: number) =>
        this.#length(order, start, stop, 0),
      snapshotByteLength: (start: number, stop: number) =>
        this.#length(order, start, stop, snapshotPrefix),
      frameInto: (target: Uint8Array, start: number, stop: number) =>
        this.#write(order, start, stop, undefined, destination(target)),
      snapshotInto: (
        target: Uint8Array,
        stream: bigint,
        revision: bigint,
        start: number,
        stop: number,
      ) =>
        this.#write(
          order,
          start,
          stop,
          snapshotHeader(stream, revision),
          destination(target),
        ),
      frame: (start: number, stop: number) => this.#write(order, start, stop),
      snapshot: (
        stream: bigint,
        revision: bigint,
        start: number,
        stop: number,
      ) => this.#write(order, start, stop, snapshotHeader(stream, revision)),
    });
  }

  changes(
    base: Checkpoint,
    revision: bigint,
    positions: readonly number[],
    sourcePositions?: readonly number[],
  ) {
    check(this.#bytes[4] === Layout.General, "deltas require General rows");
    const { stream, revision: prior, count } = base;
    u64(stream);
    u64(prior);
    u64(revision);
    counts(this.#schema, count);
    if (
      revision <= prior ||
      (sourcePositions === undefined && count !== this.length)
    )
      throw new SnapshotMismatch("incompatible delta");
    const targets = orderOf(this.#schema, positions, count, true);
    const order =
      sourcePositions === undefined
        ? targets
        : orderOf(this.#schema, sourcePositions, this.length);
    check(order.length === targets.length, "replacement count");
    const prefix = new Uint8Array(36 + 4 * targets.length),
      dv = view(prefix);
    dv.setUint32(0, 0x31445343, true);
    dv.setBigUint64(4, stream, true);
    dv.setBigUint64(12, prior, true);
    dv.setBigUint64(20, revision, true);
    dv.setUint32(28, count, true);
    dv.setUint32(32, targets.length, true);
    for (let i = 0; i < targets.length; i++)
      dv.setUint32(36 + 4 * i, targets[i], true);
    return this.#write(order, 0, order.length, prefix);
  }

  replaced(positions: readonly number[], patch: PreparedBatch): PreparedBatch {
    check(
      patch instanceof PreparedRecords && #bytes in patch,
      "prepared patch required",
    );
    const offsets = this.#offsets,
      changed = patch.#offsets;
    const h = offsets[0];
    check(
      h === changed[0] &&
        samePacket(this.#bytes.subarray(0, 16), patch.#bytes.subarray(0, 16)) &&
        samePacket(this.#bytes.subarray(24, h), patch.#bytes.subarray(24, h)),
      "replacement schema",
    );
    const targets = orderOf(this.#schema, positions, this.length, true);
    check(patch.length === targets.length, "replacement count");
    if (!targets.length) return this;
    if (targets.length === this.length) return patch;
    let n = this.#size + (patch.#size - h);
    for (const i of targets) n -= this.#rowLength(i);
    check(n <= maxBytes, "byte limit");
    const retained = this.#edits;
    if (
      targets.length + (retained?.rows.size ?? 0) <=
        Math.min(editRows, this.length / 32) &&
      patch.#size - h + (retained?.bytes ?? 0) <= editBytes
    ) {
      const map = new Map(retained?.rows);
      let bytes = retained?.bytes ?? 0;
      for (let i = 0; i < targets.length; i++) {
        const row =
          patch.#edits?.rows.get(i) ??
          patch.#bytes.slice(changed[i], changed[i + 1]);
        bytes += row.length - (map.get(targets[i])?.length ?? 0);
        map.set(targets[i], row);
      }
      // Targets alone are already sorted. Merge old and new keys only if needed.
      const rows = retained
        ? new Map([...map].sort((a, b) => a[0] - b[0]))
        : map;
      return new PreparedRecords(
        captureKey,
        this.#schema,
        this.#bytes,
        offsets,
        n,
        { rows, bytes },
      );
    }
    const out = new Uint8Array(n),
      ends = new Uint32Array(offsets.length);
    out.set(this.#bytes.subarray(0, h));
    view(out).setUint32(20, n - h, true);
    let at = h,
      j = 0;
    ends[0] = at;
    const put = (row: Uint8Array) => {
      out.set(row, at);
      at += row.length;
      ends[++j] = at;
    };
    const dense = (src: PreparedRecords, lo: number, hi: number) => {
      const p = src.#offsets;
      out.set(src.#bytes.subarray(p[lo], p[hi]), at);
      const delta = at - p[lo];
      for (let i = lo; i < hi; i++) ends[++j] = p[i + 1] + delta;
      at = p[hi] + delta;
    };
    const copy = (src: PreparedRecords, first: number, stop: number) => {
      if (first === stop) return;
      if (!src.#edits) dense(src, first, stop);
      else src.#spans(first, stop, (lo, hi) => dense(src, lo, hi), put);
    };
    let start = 0;
    for (let k = 0; k < targets.length; ) {
      copy(this, start, targets[k]);
      const begin = k;
      start = targets[k++] + 1;
      while (k < targets.length && targets[k] === start) {
        k++;
        start++;
      }
      copy(patch, begin, k);
    }
    copy(this, start, this.length);
    return new PreparedRecords(captureKey, this.#schema, out, ends);
  }
}

/** Bind a trusted template to client names in increasing field-ID order. */
export class NamedCodec<T extends object = Record<string, Cell>> {
  readonly #schema: Schema;
  readonly #names: readonly string[];
  readonly #plan: NamedPlan;
  /** Rust emits the optional trusted constructor for all four layouts.
   * It consumes every checked cell in ID order synchronously, once per row. */
  constructor(
    template: Uint8Array,
    names: readonly string[],
    build?: BuildRow<T>,
  ) {
    const header = frameInput(template, true, 24 + 1024 * 12);
    this.#schema = schemaFromTemplate(header);
    check(
      Array.isArray(names) && names.length === this.#schema.fields.length,
      "name count",
    );
    const captured = new Array<string>(this.#schema.fields.length);
    for (let i = 0; i < captured.length; i++) {
      const name = names[i];
      captured[i] = name;
      check(
        typeof name === "string" &&
          !reservedNames.has(name) &&
          !/[\x00-\x1f\x7f-\x9f\u2028\u2029\ud800-\udfff]/u.test(name),
        "invalid field name",
      );
    }
    const keys = new Set(captured);
    check(keys.size === captured.length, "duplicate name");
    this.#names = captured;
    this.#plan = {
      header,
      keys,
      template: view(header),
      integers: this.#schema.fields.every((f) => !f.mode && f.kind <= Kind.I64),
      hint: this.#schema.fields.reduce(
        (n, f) =>
          n +
          (f.kind >= Kind.Text
            ? Math.min(f.maxLen || 16, 16) + 4
            : sizes[f.kind]) +
          (f.mode ? 1 : 0),
        0,
      ),
      minimum: this.#schema.fields.reduce(
        (n, f) => n + minimum(f, Layout.General),
        0,
      ),
      build,
    };
  }

  encode(rows: readonly T[], layout: number = Layout.General): Uint8Array {
    return encodeRows(
      this.#schema,
      rows,
      layout,
      this.#names,
      undefined,
      this.#plan,
    );
  }

  /** Encode already ordered, packed columns. The caller owns row identity
   * and revision consistency. No input buffer is retained. */
  encodeColumns(count: number, columns: readonly ColumnInput[]): Uint8Array {
    return encodeColumns(this.#schema, this.#plan.header, count, columns);
  }

  #rowFrame(bytes: Uint8Array, expected: number) {
    const frame = frameBody(this.#schema, new Reader(bytes), this.#plan);
    check(frame.layout === expected, "unexpected row layout");
    return frame;
  }

  /** Check a complete General or explicit Compact frame without retaining data. */
  validateFrame(frame: Uint8Array, layout: number = Layout.General): number {
    rowLayout(layout);
    const { body, n } = this.#rowFrame(frameInput(frame, false), layout);
    body.checkRows(this.#schema.fields, n, this.#plan, layout);
    return n;
  }

  /** Own and check a whole frame. Callers authorize each selection. */
  prepareFrame(
    frame: Uint8Array,
    layout: number = Layout.General,
  ): PreparedBatch {
    rowLayout(layout);
    const bytes = frameInput(frame, true);
    const { body, n } = this.#rowFrame(bytes, layout);
    const offsets = new Uint32Array(n + 1);
    body.checkRows(this.#schema.fields, n, this.#plan, layout, offsets);
    return new PreparedRecords(captureKey, this.#schema, bytes, offsets);
  }

  /** Capture the entire input as General or explicit Compact rows. */
  prepare(rows: readonly T[], layout: number = Layout.General): PreparedBatch {
    rowLayout(layout);
    check(Array.isArray(rows), "row array required");
    const n = rows.length;
    counts(this.#schema, n);

    const offsets = new Uint32Array(n + 1);
    const packet = encodeRows(
      this.#schema,
      rows,
      layout,
      this.#names,
      undefined,
      this.#plan,
      offsets,
    );
    return new PreparedRecords(captureKey, this.#schema, packet, offsets);
  }

  decode(frame: Uint8Array): T[] {
    return decodeRows(
      this.#schema,
      new Reader(frameInput(frame, false)),
      this.#names,
      this.#plan,
    ) as T[];
  }

  /** Send a complete page. Stream membership and ordering must stay stable. */
  snapshot(
    stream: bigint,
    revision: bigint,
    rows: readonly T[],
    layout: number = Layout.General,
  ): Uint8Array {
    const w = new Writer();
    w.word(0x31535343);
    w.wide(stream);
    w.wide(revision);
    return encodeRows(this.#schema, rows, layout, this.#names, w, this.#plan);
  }

  /** Write sorted, unique replacements without reconstructing the full page. */
  changes(
    base: Checkpoint,
    revision: bigint,
    replacements: readonly (readonly [number, T])[],
  ): Uint8Array {
    check(Array.isArray(replacements), "replacement array required");
    limits(this.#schema, base.count, Layout.General);
    uint(replacements.length, base.count);
    const w = new Writer();
    w.word(0x31445343);
    w.wide(base.stream);
    w.wide(base.revision);
    w.wide(revision);
    if (revision <= base.revision)
      throw new SnapshotMismatch("revision must increase");
    w.word(base.count);
    w.word(replacements.length);
    const rows: T[] = [];
    let previous = -1;
    for (const pair of replacements) {
      check(
        Array.isArray(pair) && pair.length === 2,
        "expected position and row",
      );
      const [position, row] = pair;
      uint(position, base.count - 1, previous + 1);
      previous = position;
      w.word(position);
      rows.push(row);
    }
    check(rows.length === replacements.length, "delta count");
    return encodeRows(
      this.#schema,
      rows,
      Layout.General,
      this.#names,
      w,
      this.#plan,
    );
  }

  /** Open a full snapshot for an independently authorized stream. */
  open(stream: bigint, data: Uint8Array): NamedSnapshot<T> {
    u64(stream);
    return this.#full(stream, frameInput(data, false));
  }

  /** Keep one immutable page while a stream remains authorized. Drop the
   * receiver on a scope or selection change. Reauthorize every delivery. */
  receiver(stream: bigint): CheckedSnapshotReceiver<T> {
    u64(stream);
    const byteKeys = this.#names.filter(
      (_, i) => this.#schema.fields[i].kind === Kind.Bytes,
    );
    let current: NamedSnapshot<T> | undefined;
    let complete: Uint8Array | undefined;
    let busy = false;
    const receive = (
      message: Uint8Array,
      verify?: SnapshotVerifier<T>,
    ): NamedSnapshot<Readonly<T>> => {
      check(!busy, "receiver busy");
      busy = true;
      try {
        const input = frameInput(message, false);
        if (current && complete && samePacket(complete, input)) {
          if (verify)
            check(
              verify(current, current, noReplacements) === true,
              "snapshot rejected",
            );
          return current;
        }
        let fresh: readonly T[];
        let packet: Uint8Array | undefined;
        let next: NamedSnapshot<T>;
        let positions: readonly number[] | null = null;
        if (isDelta(input)) {
          check(current !== undefined, "snapshot signature");
          const { snapshot, indices, changes } = readDelta(
            this.#schema,
            current,
            input,
            this.#names,
            this.#plan,
            true,
          );
          next = this.#page(snapshot);
          // Unchanged rows were frozen before the previous publication.
          fresh = changes;
          if (verify)
            positions = indices.length
              ? Object.freeze(indices)
              : noReplacements;
        } else {
          packet = new Uint8Array(input);
          next = this.#full(stream, packet, current?.checkpoint);
          fresh = next.rows;
        }
        if (byteKeys.length) {
          for (const row of fresh)
            freezeRow(row as Record<string, Cell>, byteKeys);
        } else {
          for (let i = 0; i < fresh.length; i++) Object.freeze(fresh[i]);
        }
        Object.freeze(next.rows);
        if (verify)
          check(verify(current, next, positions) === true, "snapshot rejected");
        current = next;
        complete = packet;
        return next;
      } finally {
        busy = false;
      }
    };
    return Object.freeze({
      accept: (message: Uint8Array) => receive(message),
      acceptChecked: (message: Uint8Array, verify: SnapshotVerifier<T>) => {
        check(typeof verify === "function", "expected verifier");
        return receive(message, verify);
      },
    });
  }

  #full(
    stream: bigint,
    data: Uint8Array,
    previous?: Checkpoint,
  ): NamedSnapshot<T> {
    check(data.length <= maxBytes, "byte limit");
    const r = new Reader(data);
    check(r.word() === 0x31535343, "snapshot signature");
    const actual = r.wide(),
      revision = r.wide();
    check(r.limit - r.at >= 24, "short frame");
    if (
      stream !== actual ||
      (previous &&
        (revision <= previous.revision ||
          r.dv.getUint32(r.at + 16, true) !== previous.count))
    ) {
      throw new SnapshotMismatch("incompatible snapshot");
    }
    const rows = decodeRows(this.#schema, r, this.#names, this.#plan) as T[];
    return this.#page({ stream, revision, rows });
  }

  #page(snapshot: Snapshot<T>): NamedSnapshot<T> {
    const { stream, revision, rows } = snapshot;
    const checkpoint = Object.freeze({ stream, revision, count: rows.length });
    return Object.freeze({
      stream,
      revision,
      rows,
      checkpoint,
      refresh: (message: Uint8Array) => {
        const data = frameInput(message, false);
        if (isDelta(data)) {
          return this.#page(
            readDelta(this.#schema, snapshot, data, this.#names, this.#plan)
              .snapshot,
          );
        }
        return this.#full(stream, data, checkpoint);
      },
    });
  }
}
