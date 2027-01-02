// Bound DOM work per repaint, never the number of reachable records.
export function pages(name, size) {
  let offset = 0, previous;
  return {
    move(direction) { offset = Math.max(0, offset + direction * size); },
    read(rows, context) {
      if (context !== previous) offset = 0;
      previous = context;
      offset = Math.min(offset, Math.max(0, Math.floor((rows.length - 1) / size) * size));
      const end = Math.min(rows.length, offset + size);
      const button = (step, label, disabled) =>
        `<button data-page="${name}" data-step="${step}"${disabled ? " disabled" : ""}>${label}</button>`;
      const controls = rows.length <= size ? "" :
        `<div class="between pager">${button(-1, "Previous", !offset)}<small>${offset + 1}–${end} of ${rows.length}</small>${button(1, "Next", end === rows.length)}</div>`;
      return { rows: rows.slice(offset, end), start: offset + 1, controls };
    },
  };
}
