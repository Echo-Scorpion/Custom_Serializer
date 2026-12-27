import { codec } from "inventory";
import { SnapshotMismatch } from "custom-serializer-reference";
import { render } from "view";

const $ = (id) => document.getElementById(id);
const text = (id, value) => {
  $(id).textContent = value;
};
const packets = JSON.parse($("capture").textContent);
const size = 8;
const pageNumber = new Intl.NumberFormat("en-US");
const fmt = (n) => pageNumber.format(n);
let layout = "General",
  snapshot,
  start = 0,
  changed = new Set(),
  missed = false;
let last = "start";
const stream = 741n;

function data(key) {
  return Uint8Array.from(atob(packets[layout][key].data), (c) =>
    c.charCodeAt(0),
  );
}

function table() {
  const term = $("find").value.trim().toLowerCase();
  const filter = $("filter").value;
  const visible = snapshot.rows.filter((row) => {
    if (filter === "changed" && !changed.has(row.sku)) return false;
    if (
      filter === "reorder" &&
      (!row.active || row.on_hand - row.allocated > row.reorder_at)
    )
      return false;
    if (filter === "inactive" && row.active) return false;
    return (
      !term ||
      [row.sku, row.description, row.family, row.bin].some((value) =>
        value.toLowerCase().includes(term),
      )
    );
  });
  if (start >= visible.length) start = 0;
  const end = Math.min(start + size, visible.length);
  const body = $("parts");
  body.innerHTML = render(visible, start, size);
  for (const row of body.rows) {
    const record = visible[Number(row.dataset.row)];
    if (changed.has(record.sku)) {
      row.classList.add("changed");
      row.cells[2].setAttribute(
        "aria-label",
        record.on_hand + " on hand, updated",
      );
      row.cells[0].lastElementChild.append("  ·  Updated");
    }
  }
  $("empty").hidden = visible.length !== 0;
  $("prev").disabled = start === 0;
  $("next").disabled = end === visible.length;
  $("filter").querySelector("[value='changed']").disabled = !changed.size;
  text(
    "count",
    visible.length > 1
      ? start + 1 + "–" + end + " of " + visible.length + " parts"
      : visible.length === 1
        ? "1 matching part"
        : "0 parts",
  );
  text(
    "page",
    visible.length
      ? start / size + 1 + " / " + Math.ceil(visible.length / size)
      : "0 / 0",
  );
}

function wire() {
  const delta = last === "one" || last === "eight";
  const binary = data(last);
  const n = binary.length,
    json = packets[layout][last].jsonBytes;
  const diff = Math.abs(1 - n / json) * 100;
  text("kind", delta ? "Delta" : "Full page");
  text("route", delta ? "General delta" : layout + " snapshot");
  text("bytes", fmt(n) + " B");
  text("jsonBytes", fmt(json) + " B");
  text(
    "gain",
    n === json
      ? "Same size"
      : diff.toFixed(1) + (n < json ? "% smaller" : "% larger"),
  );
  $("gain").classList.toggle("more", n > json);
  $("binary").style.width = (100 * n) / Math.max(n, json) + "%";
  $("jsonBar").style.width = (100 * json) / Math.max(n, json) + "%";
  text(
    "scope",
    delta
      ? "Last accepted update vs the same JSON patch. All layouts use General for deltas."
      : "Last accepted snapshot vs the same 200 rows in UTF-8 JSON. Includes message headers.",
  );
  const header = [];
  for (let i = 0; i < (delta ? 36 : 20); i += 8) {
    const bytes = binary.subarray(i, Math.min(i + 8, delta ? 36 : 20));
    header.push(
      Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join(" "),
    );
  }
  text("hex", header.join("\n"));
  const dv = new DataView(binary.buffer);
  const revision = dv.getBigUint64(delta ? 20 : 12, true);
  text(
    "meta",
    String.fromCharCode(...binary.subarray(0, 4)) +
      " · Stream " +
      dv.getBigUint64(4, true) +
      (delta ? " · Base " + dv.getBigUint64(12, true) : "") +
      " · Revision " +
      revision +
      (delta
        ? " · " + dv.getUint32(32, true) + " replacement(s)"
        : " · Schema " + dv.getUint32(28, true)),
  );
}

function state(headline, description, warn = false) {
  text("event", headline);
  text("detail", description);
  $("event").parentElement.classList.toggle("warn", warn);
  const revision = Number(snapshot.revision);
  for (const [i, step] of document.querySelectorAll(".steps span").entries()) {
    step.classList.toggle("done", 17 + i < revision);
    if (17 + i === revision) step.setAttribute("aria-current", "step");
    else step.removeAttribute("aria-current");
  }
  $("skip").disabled = revision !== 17 || missed;
  $("advance").disabled = false;
  text(
    "action",
    missed
      ? "Recover with full snapshot"
      : revision === 17
        ? "Apply one change"
        : revision === 18
          ? "Apply eight changes"
          : "Replay from start",
  );
  table();
  wire();
}

function resetFilters(filter = "all") {
  $("filter").value = filter;
  $("find").value = "";
  start = 0;
}

function reset() {
  last = "start";
  snapshot = codec.open(stream, data(last));
  changed.clear();
  missed = false;
  resetFilters();
  state(
    "Full page loaded",
    "Apply a delivery to one part, or skip the update to test recovery.",
  );
}

function checkRejection(bytes, expected) {
  const before = snapshot;
  try {
    snapshot.refresh(bytes);
  } catch (error) {
    if (!(error instanceof expected) || before !== snapshot) throw error;
    return;
  }
  throw new Error("Invalid packet was accepted");
}

$("advance").onclick = () => {
  if (snapshot.revision === 19n) {
    reset();
    return;
  }
  const before = snapshot;
  last = missed ? "recover" : snapshot.revision === 17n ? "one" : "eight";
  snapshot = snapshot.refresh(data(last));
  changed = new Set(
    snapshot.rows
      .filter((row, i) => row.on_hand !== before.rows[i].on_hand)
      .map((row) => row.sku),
  );
  resetFilters("changed");
  if (missed) {
    missed = false;
    state(
      "Recovered at revision 19",
      "The full page replaced revision 17. Showing all eight affected parts.",
    );
  } else if (last === "one") {
    state(
      "Delivery applied",
      before.rows.at(-1).sku +
        " went from " +
        before.rows.at(-1).on_hand +
        " to " +
        snapshot.rows.at(-1).on_hand +
        " on hand. Showing the changed part.",
    );
  } else {
    state(
      "Eight parts updated",
      "Showing the eight replacements. The other 192 records are shared with revision 18.",
    );
  }
};
$("skip").onclick = () => {
  checkRejection(data("eight"), SnapshotMismatch);
  missed = true;
  state(
    "Missing revision 18",
    "The client rejected a delta based on revision 18. Revision 17 remains intact.",
    true,
  );
};
$("damage").onclick = () => {
  // Use a valid new revision so a bad base cannot mask the short packet.
  if (snapshot.revision === 19n) {
    const packet = data("recover").slice(0, -1);
    new DataView(packet.buffer).setBigUint64(12, 20n, true);
    checkRejection(packet, RangeError);
  } else {
    const key = missed
      ? "recover"
      : snapshot.revision === 17n
        ? "one"
        : "eight";
    checkRejection(data(key).subarray(0, -1), RangeError);
  }
  state(
    "Truncated packet rejected",
    "One byte was missing. All 200 parts and revision " +
      snapshot.revision +
      " are unchanged.",
    true,
  );
};
for (const button of document.querySelectorAll(".layouts button")) {
  button.onclick = () => {
    if (layout === button.textContent) return;
    layout = button.textContent;
    for (const option of document.querySelectorAll(".layouts button")) {
      option.setAttribute("aria-pressed", String(option === button));
    }
    reset();
  };
}
$("filter").onchange = $("find").oninput = () => {
  start = 0;
  table();
};
$("prev").onclick = () => {
  start -= size;
  table();
};
$("next").onclick = () => {
  start += size;
  table();
};
$("clear").onclick = () => {
  resetFilters();
  table();
};
$("reset").onclick = reset;
reset();
