# CSF1 binary format

Draft for version 0.1. All fixed-size numbers are little-endian. Numeric offsets count bytes from zero. No native struct, platform word size, implicit alignment or host byte order appears in a frame.

## Envelope

| Offset | Width | Meaning |
| ---: | ---: | --- |
| 0 | 4 | ASCII `CSF1` |
| 4 | 1 | Layout, 1 General, 2 Fixed, 3 Columnar, 4 Compact |
| 5 | 1 | Flags, must be zero |
| 6 | 2 | Nonzero field count |
| 8 | 4 | Nonzero schema ID |
| 12 | 4 | Nonzero schema version |
| 16 | 4 | Row count, zero is legal |
| 20 | 4 | Payload length excluding header and descriptors |
| 24 | 12 per field | Descriptors, strictly increasing by field ID |
| After descriptors | Payload length | Exactly one layout-specific body |

A descriptor contains a nonzero 16-bit field ID, an 8-bit kind, an 8-bit presence mode, a 32-bit byte bound and a 32-bit semantic tag. No two IDs may repeat. The byte bound is zero for unbounded text and bytes and must be zero for scalars. Tags distinguish otherwise identical physical types such as quantity and days. A tag of zero means no special semantics. Applications assign IDs and tags. Renames preserve field identity. A change in meaning needs a new tag and a deliberate version decision.

## Values

| Kind | Representation |
| --- | --- |
| 1, 2, 3, 4 | Unsigned 8, 16, 32, 64-bit integer |
| 5, 6, 7, 8 | Signed two's-complement 8, 16, 32, 64-bit integer |
| 9, 10 | Finite IEEE 754 binary32, binary64 including signed zero |
| 11 | Boolean, one byte 0 or 1 |
| 12 | UTF-8 text, length in bytes |
| 13 | Opaque bytes |

Required fields (mode 0) have no prefix. Nullable fields (mode 1) have a one-byte prefix of 1 for null or 2 for present. Optional fields (mode 2) also allow prefix 0 for missing. Only a present value carries data. In Fixed, unused slot bytes are always zero. Empty text and an empty byte sequence are present values of length zero. Do not strip a BOM, normalize text or reinterpret exact amount strings.

### General

Emit each record in order, writing each field in descriptor order. Prefix variable-size values with a 32-bit byte count. Exact lengths forbid trailing data.

A template is a General frame with zero rows and zero payload bytes. A receiver can import the descriptors from a trusted application resource and require incoming batches to match them.

### Fixed

Use row order as in General. Every field has a fixed payload slot plus any presence prefix. Scalars take their native wire width. Text and bytes require a positive bound. A present string or byte sequence uses a 32-bit length, then its bytes, then zeroes up to the declared bound. Null and missing values reserve the entire payload slot and fill it with zeroes. An oversized value fails. Never truncate data to fit.

### Columnar

Start with an offset directory of one more 32-bit word than the field count. Offsets are measured from the end of the directory. The first is zero, entries are nondecreasing and the final one is the exact length of the remaining bytes. Column i spans [offset i, offset i+1). Each column is exactly the row count of General cells for that field, in original row order. A zero-row frame has an all-zero directory.

### Compact

Use General ordering and presence. Encode unsigned integers and lengths as shortest-form unsigned LEB128 with seven low-order bits per byte and the high bit indicating continuation. Reject overlong forms and numbers outside their declared width. Signed integers first map nonnegative n to 2n and negative n to −2n−1. Floats and booleans retain their General encoding.

## Reader rules

Check the declared layout, schema identity, version and descriptors before reading cells. Check lengths and resource limits before allocating output. Reject non-finite numbers, invalid UTF-8, invalid boolean or presence tags, inconsistent offsets, padding violations, truncation and surplus bytes. Parsing cannot establish a sender's authority. Applications must perform their own access and business checks.

### Compatible reads

Rust's `decode_compatible` mode accepts older nonzero versions of the same schema when the incoming descriptors are an exact prefix of the requested descriptors. Every additional field must be mode 2. It receives `Presence::Missing`. An older read must never guess the semantics of a field. Newer versions, reordered IDs, changed kinds, new required fields and differing tags fail. Exact mode remains available to all readers. Version declarations are promises by the producer, so changing the meaning of a field must also change its identity or tag.

## Complete snapshots

An optional CSS1 envelope identifies a full snapshot. It leaves the inner frame and all CSD1 messages unchanged. The byte limit applies to the entire message.

| Offset | Width | Meaning |
| ---: | ---: | --- |
| 0 | 4 | ASCII `CSS1` |
| 4 | 8 | Stream ID, unsigned little-endian |
| 12 | 8 | Revision, unsigned little-endian |
| 20 | Remaining bytes | One complete CSF1 frame in any agreed layout |

Check the expected stream against an independent source. To refresh a snapshot, require the same stream and row count and a strictly later revision. A complete snapshot can skip revisions. The sender must keep the ordered selection stable. A different membership, order or authorization scope needs a new stream and a new initial snapshot. Opening an initial snapshot alone establishes no freshness guarantee.

## Changes to a snapshot

A CSD1 message contains a sorted replacement list and a General frame. All offsets below are bytes. Integers are unsigned little-endian.

| Offset | Width | Meaning |
| ---: | ---: | --- |
| 0 | 4 | ASCII `CSD1` |
| 4 | 8 | Stream ID |
| 12 | 8 | Exact base revision |
| 20 | 8 | New revision, strictly greater than the base |
| 28 | 4 | Total number of rows in the base selection |
| 32 | 4 | Replacement count k |
| 36 | 4 × k | Strictly increasing zero-based positions below the row count |
| 36 + 4 × k | Remaining bytes | One complete General frame of exactly k replacement records |

Check stream, revision, size, position order, schema and all replacement values before applying changes. A zero-replacement change advances the revision. A change replaces whole rows. An omitted field inside a replacement remains omitted. Position identity depends on a stable, ordered selection. Rebuild the snapshot if membership, ordering, query, access or stream changes. Supplying a change list skips discovery and transfers responsibility for its completeness to the producer.

## Resource limits

The Rust defaults allow 64 MiB per frame, 8 MiB per text or byte value, 1,000,000 rows, 1,024 fields, 8,000,000 cells, and 128 MiB for row storage. Row storage limits the contiguous record vector. It excludes child allocations, temporary buffers, allocator overhead and custom conversions. Use tighter limits at application entry points. The [portable implementations](../bindings/README.md) use smaller row and cell limits.
