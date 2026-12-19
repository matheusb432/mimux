import { askLabel, placeLabel } from "./attention.js";

// Pango applies its line limit per paragraph.
function paragraph(text) {
  return text.replace(/[\r\n\u2028\u2029]+/gu, " ");
}

export function previewContent(entry) {
  return {
    place: paragraph(placeLabel(entry)),
    review: entry.kind === "review",
    ask: paragraph(askLabel(entry)),
    failed: entry.kind === "failed",
  };
}

/** Stage coordinates, with a gap below the panel and room for the shadow at either edge. */
export function previewPlacement({ button, monitor, naturalWidth, scale }) {
  const gap = 8 * scale;
  const width = Math.min(naturalWidth, monitor.width - 2 * gap);
  const centered = Math.round(button.x + (button.width - width) / 2);
  const left = monitor.x + gap;
  const right = monitor.x + monitor.width - gap - width;
  return {
    x: Math.max(left, Math.min(centered, right)),
    y: Math.round(button.y + button.height) + gap,
    width,
  };
}
