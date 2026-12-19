import { expect, test } from "bun:test";

import {
  AttentionQueue,
  DEFERRED_MAX,
} from "../mimux-shell@mimux.github.io/policy/attention-queue.js";

const first = { id: "one", revision: 1, tabSession: "oak" };
const second = { id: "two", revision: 1, tabSession: "oak" };
const third = { id: "three", revision: 1, tabSession: "elm" };
const review = { id: "four", revision: 1, tabSession: "ash" };

test("skips cycle threads sharing a tab and stay within each priority group", () => {
  const queue = new AttentionQueue();
  const attention = { entries: [first, second], reviews: [review, third] };
  queue.skip(first);
  queue.skip(review);
  const order = (snapshot) => queue.view(snapshot, 0).entries;
  expect(order(attention)).toEqual([second, first, third, review]);

  queue.skip(second);
  const updated = { ...first, title: "Updated" };
  const refresh = { ...attention, entries: [second, updated] };
  expect(order(refresh)).toEqual([updated, second, third, review]);
  queue.skip(updated);
  expect(order(refresh)).toEqual([second, updated, third, review]);
});

test("snoozes wake in deadline order across groups or on demand", () => {
  const queue = new AttentionQueue();
  const attention = { entries: [first, second], reviews: [review] };
  queue.snooze(first, 5, 100);
  queue.snooze(review, 1, 200);
  expect(queue.view(attention, 60_199)).toEqual({
    entries: [second],
    snoozed: [
      { entry: review, untilMs: 60_200 },
      { entry: first, untilMs: 300_100 },
    ],
    nextWakeMs: 60_200,
  });
  expect(queue.view(attention, 60_200)).toEqual({
    entries: [second, review],
    snoozed: [{ entry: first, untilMs: 300_100 }],
    nextWakeMs: 300_100,
  });
  queue.wake(first);
  expect(queue.view(attention, 60_201)).toEqual({
    entries: [first, second, review],
    snoozed: [],
    nextWakeMs: null,
  });
});

test("unavailable gaps preserve skips and snoozes, completion clears them", () => {
  const queue = new AttentionQueue();
  const attention = { entries: [first, second, third] };
  queue.skip(first);
  queue.snooze(second, 1, 0);
  queue.view({ available: false, entries: [] }, 1);
  expect(queue.view(attention, 2).entries).toEqual([third, first]);
  queue.view({ entries: [third] }, 3);
  expect(queue.view(attention, 4).entries).toEqual(attention.entries);
});

test("a new revision cancels both kinds of deferral", () => {
  const queue = new AttentionQueue();
  queue.skip(first);
  queue.snooze(second, 1, 0);
  const entries = [
    { ...first, revision: 2 },
    { ...second, revision: 2 },
  ];
  expect(queue.view({ entries }, 1).entries).toEqual(entries);
  const original = [first, second];
  expect(queue.view({ entries: original }, 2).entries).toEqual(original);
});

test("the oldest skip and snooze drop out at capacity", () => {
  const queue = new AttentionQueue();
  const requests = Array.from({ length: DEFERRED_MAX + 1 }, (_, index) => ({
    id: String(index),
    revision: 1,
  }));
  for (const request of requests) {
    queue.skip(request);
    queue.snooze(request, 1, 0);
  }
  const attention = { entries: [...requests, third] };
  expect(queue.view(attention, 0).entries).toEqual([requests[0], third]);
  expect(queue.view(attention, 60_000).entries.slice(0, 3)).toEqual([
    requests[0],
    third,
    requests[1],
  ]);
});
