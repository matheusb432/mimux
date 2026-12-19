import { expect, test } from "bun:test";

import { menuSections } from "../mimux-shell@mimux.github.io/policy/attention-menu.js";

const minute = 60_000;
const question = {
  kind: "question",
  session: "orchard",
  host: "birch",
  detail: "Use <main>\nor <dev>?",
  answers: [
    { key: "option-0", label: "<main>" },
    { key: "option-1", label: "<dev>" },
  ],
  sinceMs: 0,
};

test("the menu keeps inbox order and separates reviews and snoozes", () => {
  const failed = { ...question, kind: "failed", answers: [] };
  const review = { ...question, kind: "review" };
  const sections = menuSections(
    [failed, question, review],
    [{ entry: question, untilMs: 6 * minute + 1 }],
    2 * minute,
  );
  expect(sections.map((section) => section.title)).toEqual([
    "Needs you",
    "Completed questions",
    "Snoozed",
  ]);
  const [active, completed, asleep] = sections.map((section) => section.rows);
  expect(active.map((row) => row.entry)).toEqual([failed, question]);
  expect(active[1].answers).toEqual(question.answers);
  expect(active[1].place).toBe("orchard on birch");
  expect(active[1].ask).toBe("Use <main> or <dev>?");
  expect(active[1].age).toBe("2m");
  expect(completed[0].answers).toEqual([]);
  expect(asleep[0].answers).toEqual([]);
  expect(asleep[0].wakeIn).toBe("5m");
});

test("a typed answer directs the owner to the terminal and hides stale options", () => {
  const [section] = menuSections([{ ...question, answerTyped: true }], [], 0);
  expect(section.rows[0].answers).toEqual([]);
  expect(section.rows[0].ask).toContain("finish it in its terminal");
});

test("missing and future timestamps do not yield misleading wait times", () => {
  const rows = [null, 61 * minute, 0].map((sinceMs) => ({
    ...question,
    sinceMs,
  }));
  const [section] = menuSections(rows, [], 60 * minute);
  expect(section.rows.map((row) => row.age)).toEqual(["", "now", "1h"]);
});

test("a project can tint its icon without injecting style rules", () => {
  const entries = ["#63A4bf", "#123456; font-size: 80px"].map(
    (projectColor) => ({
      ...question,
      projectColor,
    }),
  );
  const [section] = menuSections(entries, [], 0);
  const [valid, invalid] = section.rows;
  expect(valid.color).toBe("#63A4bf");
  expect(invalid.color).toBeNull();
});
