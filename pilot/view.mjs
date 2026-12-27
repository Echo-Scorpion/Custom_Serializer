const entities = {
  "&": "&amp;",
  "<": "&lt;",
  ">": "&gt;",
  '"': "&quot;",
  "'": "&#39;",
};
export function escapeText(text) {
  return text.replace(/[&<>"']/g, (ch) => entities[ch]);
}

// This is the identical last viewport on every route, even if the page is longer.
export function render(rows, start = Math.max(0, rows.length - 16), size = 16) {
  let html = "";
  for (let i = start; i < Math.min(rows.length, start + size); i++) {
    const row = rows[i];
    const free = row.on_hand - row.allocated;
    const state = !row.active
      ? "Inactive"
      : free <= row.reorder_at
        ? "Reorder"
        : "Available";
    html +=
      '<tr data-row="' +
      i +
      '"><td><strong>' +
      escapeText(row.description) +
      "</strong><small>" +
      escapeText(row.sku) +
      "</small></td><td>" +
      escapeText(row.bin) +
      "</td><td>" +
      row.on_hand +
      "</td><td>" +
      row.allocated +
      "</td><td>" +
      free +
      '</td><td><span class="' +
      state.toLowerCase() +
      '">' +
      state +
      "</span></td></tr>";
  }
  return html;
}
