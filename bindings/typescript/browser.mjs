/** Exercise the standalone offline page in a fresh browser profile. */
import { chromium } from "playwright-core";
import assert from "node:assert/strict";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const [
  file,
  channel = process.platform === "win32" ? "msedge" : "chrome",
  shots,
] = process.argv.slice(2);
if (!file) throw new Error("Pass the path to the generated inventory.html");
const browser = await chromium.launch({ channel, headless: true });
try {
  const ctx = await browser.newContext({
    offline: true,
    viewport: { width: 1320, height: 910 },
  });
  const page = await ctx.newPage();
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text().slice(0, 240));
  });
  page.on("request", (r) => {
    if (!/^(?:file|data):/.test(r.url()))
      errors.push("unexpected network request");
  });
  const click = (id) => page.locator("#" + id).click();
  const text = (id) => page.locator("#" + id).innerText();
  const review = async (name) => {
    assert.deepEqual(errors, []);
    assert(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth,
      ),
    );
    if (shots)
      await page.screenshot({
        path: resolve(shots, name + ".png"),
        fullPage: true,
      });
  };
  await page.goto(pathToFileURL(resolve(file)).href);
  assert.deepEqual(errors, []);
  // Exercise the portable comparator in the actual offline bundle.
  const repeated = await page.evaluate(async () => {
    const { codec } = await import("inventory");
    const { Layout, Kind, NamedCodec, encode } =
      await import("custom-serializer-reference");
    const fixture = JSON.parse(document.getElementById("capture").textContent);
    const raw = Uint8Array.from(atob(fixture.General.start.data), (c) =>
      c.charCodeAt(0),
    );
    const source = codec.open(741n, raw);
    const batch = codec.prepare(source.rows);
    const bytesEqual = (a, b) =>
      a.length === b.length && a.every((v, i) => v === b[i]);
    const view = batch.pages([7, 3, 7]);
    const picked = [source.rows[7], source.rows[3], source.rows[7]];
    if (codec.validateFrame(codec.encode(source.rows)) !== source.rows.length)
      throw Error("row count");
    const small = codec.encode(source.rows, Layout.Compact);
    const compact = codec.prepareFrame(small, Layout.Compact);
    if (
      codec.validateFrame(small, Layout.Compact) !== source.rows.length ||
      !bytesEqual(
        compact.select([7, 3, 7]),
        codec.encode(picked, Layout.Compact),
      ) ||
      !bytesEqual(
        codec.prepare(picked, Layout.Compact).pages().snapshot(745n, 17n, 0, 3),
        codec.snapshot(745n, 17n, picked, Layout.Compact),
      )
    )
      throw Error("compact relay");
    const forwarded = codec.prepareFrame(codec.encode(source.rows));
    if (!bytesEqual(forwarded.select([7, 3, 7]), codec.encode(picked)))
      throw Error("relayed page");
    if (
      !bytesEqual(
        view.snapshot(745n, 17n, 0, 3),
        codec.snapshot(745n, 17n, picked),
      )
    )
      throw Error("prepared page");
    const spare = new Uint8Array(view.snapshotByteLength(0, 3) + 10).fill(144);
    const written = view.snapshotInto(spare.subarray(3), 745n, 17n, 0, 3);
    if (
      !bytesEqual(written, codec.snapshot(745n, 17n, picked)) ||
      spare[2] !== 144 ||
      spare.at(-7) !== 144
    )
      throw Error("page destination");
    const text = new NamedCodec(
      encode({ id: 9, version: 1, fields: [{ id: 1, kind: Kind.Text }] }, []),
      ["label"],
    );
    for (const label of [
      "\ufeff零",
      "\u0000Å",
      "💡".repeat(12),
      "Å".repeat(25),
      String.fromCodePoint(0x10ffff),
    ]) {
      const packet = text.encode([{ label }]);
      if (text.decode(packet)[0].label !== label)
        throw Error("changed Unicode");
      packet[packet.length - 1] = 0xff;
      let failed = false;
      try {
        text.decode(packet);
      } catch (e) {
        if (!(e instanceof TypeError)) throw e;
        failed = true;
      }
      if (!failed) throw Error("invalid UTF-8 accepted");
    }
    const ends = Uint8Array.of(0, 0, 0, 0, 1, 0, 0, 0, 8, 0, 0, 0);
    const columns = [
      {
        fieldId: 1,
        kind: Kind.Text,
        values: new TextEncoder().encode("A💡零"),
        offsets: ends,
      },
    ];
    const packed = text.encodeColumns(2, columns);
    if (
      !bytesEqual(
        packed,
        text.encode([{ label: "A" }, { label: "💡零" }], Layout.Columnar),
      )
    )
      throw Error("packed text");
    ends[4] = 2;
    let split = false;
    try {
      text.encodeColumns(2, columns);
    } catch (err) {
      if (!(err instanceof RangeError || err instanceof TypeError)) throw err;
      split = true;
    }
    if (!split) throw Error("split text accepted");
    ends[4] = 1;
    if (!bytesEqual(packed, text.encodeColumns(2, columns)))
      throw Error("packed text recovery");
    for (const layout of [Layout.General, Layout.Compact]) {
      const utf = text.encode([{ label: "A" }, { label: "💡零" }], layout);
      if (
        text.validateFrame(utf, layout) !== 2 ||
        text.prepareFrame(utf, layout).length !== 2
      )
        throw Error("unicode relay");
      utf[utf.length - 1] = 255;
      let rejected = false;
      try {
        text.prepareFrame(utf, layout);
      } catch (err) {
        if (!(err instanceof TypeError || err instanceof RangeError)) throw err;
        rejected = true;
      }
      if (!rejected) throw Error("invalid text accepted");
      rejected = false;
      try {
        text.validateFrame(utf, layout);
      } catch (err) {
        if (!(err instanceof TypeError || err instanceof RangeError)) throw err;
        rejected = true;
      }
      if (!rejected) throw Error("invalid text accepted during validation");
    }
    const patch = codec.prepare([source.rows[3]]);
    const delta = patch.changes(source.checkpoint, 18n, [7], [0]);
    if (
      !bytesEqual(
        delta,
        codec.changes(source.checkpoint, 18n, [[7, source.rows[3]]]),
      )
    )
      throw Error("prepared delta");
    const checked = codec.receiver(741n);
    const base = checked.acceptChecked(
      raw,
      (prior, next, changes) =>
        prior === undefined &&
        next.revision === source.revision &&
        changes === null,
    );
    let denied = false;
    try {
      checked.acceptChecked(delta, () => false);
    } catch (error) {
      if (!(error instanceof RangeError)) throw error;
      denied = true;
    }
    if (!denied || checked.accept(raw) !== base)
      throw Error("failed update replaced prior page");
    const next = checked.acceptChecked(
      delta,
      (prior, page, positions) =>
        prior === base &&
        page.revision === 18n &&
        positions?.length === 1 &&
        positions[0] === 7 &&
        Object.isFrozen(positions),
    );
    if (next.rows[8] !== base.rows[8] || !Object.isFrozen(next.rows[7]))
      throw Error("changed row ownership");
    const empty = codec.changes(next.checkpoint, 19n, []);
    const newer = checked.acceptChecked(
      empty,
      (prior, page, positions) =>
        prior === next &&
        page.revision === 19n &&
        page.rows === next.rows &&
        Object.isFrozen(page.rows) &&
        positions?.length === 0 &&
        Object.isFrozen(positions),
    );
    const all = codec.changes(
      newer.checkpoint,
      20n,
      source.rows.map((row, i) => [i, row]),
    );
    const corrupt = all.slice();
    new DataView(corrupt.buffer).setUint32(40, 0, true);
    let invalid = false;
    try {
      checked.acceptChecked(corrupt, () => {
        throw Error("invalid table reached approval");
      });
    } catch (error) {
      if (!(error instanceof RangeError)) throw error;
      invalid = true;
    }
    if (!invalid) throw Error("duplicate replacement position");
    const restored = checked.acceptChecked(
      all,
      (prior, page, positions) =>
        prior === newer &&
        page.revision === 20n &&
        positions?.length === source.rows.length &&
        positions.every((p, i) => p === i) &&
        Object.isFrozen(positions) &&
        Object.isFrozen(page.rows) &&
        page.rows.every(Object.isFrozen),
    );
    if (!bytesEqual(codec.encode(restored.rows), codec.encode(source.rows)))
      throw Error("full replacement bytes");
    const updated = batch.replaced([7], patch);
    if (
      !bytesEqual(
        updated.pages().frame(0, 200),
        codec.encode(source.refresh(delta).rows),
      )
    )
      throw Error("prepared replacement");
    const rows = source.rows.slice(0, 1);
    let tested = 0;
    for (const layout of Object.values(Layout)) {
      const packet = codec.snapshot(745n, 17n, rows, layout);
      const padded = new Uint8Array(packet.length + 5);
      const bytes = padded.subarray(3, 3 + packet.length);
      bytes.set(packet);
      for (let i = 0; i < bytes.length; i++) {
        const reader = codec.receiver(745n);
        const first = reader.accept(packet);
        if (reader.accept(bytes) !== first) throw Error("exact repeat");
        bytes[i] ^= 128;
        let changed;
        try {
          changed = reader.accept(bytes);
        } catch (error) {
          if (!(error instanceof RangeError)) throw error;
        }
        if (changed === first)
          throw Error("accepted changed bytes as a repeat");
        bytes[i] ^= 128;
        tested++;
      }
    }
    return tested;
  });
  assert(repeated > 0);
  assert.equal(await text("event"), "Full page loaded");
  assert.equal(await text("count"), "1–8 of 200 parts");
  assert.equal(await text("bytes"), "19,284 B");
  assert.equal(await text("jsonBytes"), "46,262 B");
  await review("inventory");
  await click("next");
  assert.equal(await text("count"), "9–16 of 200 parts");
  await click("prev");
  await page.fill("#find", "P-00127");
  assert.equal(await text("count"), "1 matching part");
  await page.fill("#find", "<no match>");
  assert(await page.isVisible("#empty"));
  await click("clear");
  await page.selectOption("#filter", "inactive");
  assert.equal(await page.locator("td .inactive").count(), 8);
  await page.selectOption("#filter", "reorder");
  assert.equal(await page.locator("td .reorder").count(), 8);
  await click("reset");
  const sizes = new Set();
  for (const name of ["General", "Compact", "Columnar", "Fixed"]) {
    await page.getByRole("button", { name, exact: true }).click();
    sizes.add(await text("bytes"));
    await click("damage");
    assert.equal(await text("event"), "Truncated packet rejected");
    await click("skip");
    assert.equal(await text("event"), "Missing revision 18");
    assert(await page.isDisabled("#skip"));
    await click("damage");
    await click("advance");
    assert.equal(await text("event"), "Recovered at revision 19");
    const final = await text("parts");
    await click("reset");
    await click("advance");
    assert.equal(await text("event"), "Delivery applied");
    assert.equal(await text("bytes"), "329 B");
    assert.equal(await text("jsonBytes"), "312 B");
    assert.match(await text("gain"), /larger/);
    assert.equal(await page.locator("tr.changed").count(), 1);
    await click("damage");
    await click("advance");
    assert.equal(await text("parts"), final);
    assert.equal(await page.locator("tr.changed").count(), 8);
    await page.click("summary");
    assert.match(await text("meta"), /CSD1 .*Base 18 .*Revision 19/);
    await page.click("summary");
    if (name === "Compact") await review("refresh");
    await click("damage");
    assert.equal(await text("event"), "Truncated packet rejected");
    await click("advance");
  }
  assert.equal(sizes.size, 4);
  await page.setViewportSize({ width: 390, height: 844 });
  await click("skip");
  await review("mobile");
  await click("advance");
  assert.equal(await text("event"), "Recovered at revision 19");
  await page.setViewportSize({ width: 320, height: 650 });
  await review("narrow");
  assert(
    await page
      .locator(".scroll")
      .evaluate((element) => element.scrollWidth <= element.clientWidth),
  );
  assert.deepEqual(errors, []);
  console.log(
    "Offline inventory passed in " +
      channel +
      " on desktop and phone widths, including both recovery paths",
  );
} finally {
  await browser.close();
}
