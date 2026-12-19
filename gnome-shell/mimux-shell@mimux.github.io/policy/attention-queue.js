import { waitKey } from "./attention.js";

export const DEFERRED_MAX = 256;

function trimOldest(items) {
  if (items.size > DEFERRED_MAX) {
    items.delete(items.keys().next().value);
  }
}

export class AttentionQueue {
  #skipped = new Set();
  #snoozed = new Map();

  skip(entry) {
    const key = waitKey(entry);
    this.#skipped.delete(key);
    this.#skipped.add(key);
    trimOldest(this.#skipped);
  }

  snooze(entry, minutes, nowMs) {
    const key = waitKey(entry);
    this.#snoozed.delete(key);
    this.#snoozed.set(key, nowMs + minutes * 60_000);
    trimOldest(this.#snoozed);
  }

  wake(entry) {
    this.#snoozed.delete(waitKey(entry));
  }

  view({ entries, reviews = [], available }, nowMs) {
    if (available === false) {
      return { entries: [], snoozed: [], nextWakeMs: null };
    }
    const current = new Map(
      [...entries, ...reviews].map((entry) => [waitKey(entry), entry]),
    );
    const snoozed = [];
    for (const [key, untilMs] of this.#snoozed) {
      const entry = current.get(key);
      if (entry && untilMs > nowMs) {
        snoozed.push({ entry, untilMs });
      } else {
        this.#snoozed.delete(key);
      }
    }
    snoozed.sort((a, b) => a.untilMs - b.untilMs);

    const ranks = new Map();
    for (const key of this.#skipped) {
      if (current.has(key)) {
        ranks.set(key, ranks.size + 1);
      } else {
        this.#skipped.delete(key);
      }
    }
    const rank = (entry) => ranks.get(waitKey(entry)) ?? 0;
    const active = (group) =>
      group
        .filter((entry) => !this.#snoozed.has(waitKey(entry)))
        .sort((a, b) => rank(a) - rank(b));
    return {
      entries: [...active(entries), ...active(reviews)],
      snoozed,
      nextWakeMs: snoozed[0]?.untilMs ?? null,
    };
  }
}
