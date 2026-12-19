import { expect, test } from "bun:test";
import {
  decodeAttention,
  waitKey,
} from "../mimux-shell@mimux.github.io/policy/attention.js";
import {
  delivery,
  quietWhileAnswering,
} from "../mimux-shell@mimux.github.io/policy/attention-delivery.js";

const [atlas, quill, fern] = decodeAttention({
  entries: [
    { id: "a", session: "atlas", host: "ridge" },
    { id: "q", session: "quill" },
    { id: "f", session: "fern" },
  ],
}).entries;

test("answering quiets arrivals in the open menu, focused inbox or a previously waiting tab", () => {
  const view = { entries: [atlas], seen: new Set([waitKey(atlas)]) };
  expect(quietWhileAnswering({ ...view, menuOpen: true })).toBe(true);
  expect(
    quietWhileAnswering({ ...view, inboxOpen: true, quakeFocused: true }),
  ).toBe(true);
  expect(
    quietWhileAnswering({ ...view, inboxOpen: true, quakeFocused: false }),
  ).toBe(false);
  expect(quietWhileAnswering({ ...view, focusedTab: atlas })).toBe(true);
  expect(
    quietWhileAnswering({ ...view, focusedTab: { ...atlas, host: "" } }),
  ).toBe(false);
  expect(
    quietWhileAnswering({ ...view, focusedTab: atlas, seen: new Set() }),
  ).toBe(false);
});

test("the quiet summary follows new waits and releases just the ones still pending", () => {
  const first = delivery({
    entries: [atlas, quill],
    post: [quill],
    quiet: true,
  });
  expect(first.post).toEqual([]);
  expect(first.summary.entries).toEqual([quill]);
  const second = delivery({
    entries: [atlas, quill, fern],
    post: [fern],
    quiet: true,
    summary: first.summary,
  });
  expect(second.summary.entries).toEqual([quill, fern]);
  const left = delivery({
    entries: [atlas, fern],
    post: [],
    quiet: false,
    summary: second.summary,
  });
  expect(left.summary).toBeNull();
  expect(left.post).toEqual([fern]);
  expect(
    delivery({
      entries: [atlas],
      post: [],
      quiet: false,
      summary: second.summary,
    }).summary,
  ).toBeNull();
});

test("leaving with several waits releases one banner, and a new revision is independent", () => {
  const entries = [quill, fern];
  const held = delivery({ entries, post: entries, quiet: true });
  const left = delivery({
    entries,
    post: [],
    quiet: false,
    summary: held.summary,
  });
  expect(left.summary).toEqual({ entries, quiet: false });
  expect(left.post).toEqual([]);
  const changed = { ...fern, revision: 2 };
  const next = delivery({
    entries: [quill, changed],
    post: [changed],
    quiet: false,
    summary: left.summary,
  });
  expect(next.summary).toEqual({ entries: [quill], quiet: false });
  expect(next.post).toEqual([changed]);
});
