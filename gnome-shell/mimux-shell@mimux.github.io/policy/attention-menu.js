import { askLabel, placeLabel } from "./attention.js";

export const SNOOZE_MINUTES = [5, 15, 60];

const CATEGORY = {
  permission: "Permission",
  question: "Question",
  failed: "Failed",
  review: "Review",
};

function ageLabel(sinceMs, nowMs) {
  if (!Number.isFinite(sinceMs)) {
    return "";
  }
  const minutes = Math.floor((nowMs - sinceMs) / 60_000);
  if (minutes < 1) {
    return "now";
  }
  if (minutes < 60) {
    return `${minutes}m`;
  }
  return minutes < 1440
    ? `${Math.floor(minutes / 60)}h`
    : `${Math.floor(minutes / 1440)}d`;
}

function menuRow(entry, nowMs, untilMs = null) {
  const review = entry.kind === "review";
  const ask = entry.answerTyped
    ? askLabel(entry)
    : entry.detail || (review ? entry.title : askLabel(entry));
  return {
    entry,
    color: /^#[\da-f]{6}$/iu.test(entry.projectColor)
      ? entry.projectColor
      : null,
    place: placeLabel(entry),
    category: CATEGORY[entry.kind],
    ask: ask.replace(/[\r\n\u2028\u2029]+/gu, " "),
    age: ageLabel(entry.sinceMs, nowMs),
    answers:
      entry.answerTyped || review || untilMs !== null ? [] : entry.answers,
    wakeIn:
      untilMs === null ? null : `${Math.ceil((untilMs - nowMs) / 60_000)}m`,
  };
}

export function menuSections(entries, snoozed, nowMs) {
  const sections = [];
  for (const entry of entries) {
    const title = entry.kind === "review" ? "Completed questions" : "Needs you";
    if (sections.at(-1)?.title !== title) {
      sections.push({ title, rows: [] });
    }
    sections.at(-1).rows.push(menuRow(entry, nowMs));
  }
  if (snoozed.length) {
    sections.push({
      title: "Snoozed",
      rows: snoozed.map(({ entry, untilMs }) => menuRow(entry, nowMs, untilMs)),
    });
  }
  return sections;
}
