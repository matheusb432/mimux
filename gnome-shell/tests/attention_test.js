import { expect, test } from "bun:test";

import {
  AttentionMark,
  decodeAttention,
  EMPTY_ATTENTION,
  EntryTarget,
  entryTarget,
  indicatorClick,
  indicatorView,
  askLabel,
  placeLabel,
  notificationContent,
  openSessionCommandline,
  planNotifications,
  refusalContent,
  SEEN_WAITS_MAX,
  UNAVAILABLE_ATTENTION,
  waitKey,
} from "../mimux-shell@mimux.github.io/policy/attention.js";

function entry(id, overrides = {}) {
  return {
    id,
    revision: 1,
    session: id,
    host: "",
    maker: "Claude",
    title: "",
    kind: "permission",
    detail: "just test",
    "since-ms": 1000,
    answers: [
      ["allow-once", "Allow once"],
      ["deny", "Deny"],
    ],
    ...overrides,
  };
}

const attention = (...entries) =>
  decodeAttention({ mark: "needs-owner", entries });

test("attention reads missing and malformed keys as defaults", () => {
  expect(decodeAttention(undefined)).toBe(EMPTY_ATTENTION);
  expect(decodeAttention({ mark: "needs-owner", entries: [] })).toBe(
    EMPTY_ATTENTION,
  );
  const read = decodeAttention({
    entries: [{ id: "a", answers: [["deny"], ["retry", "Retry turn"]] }, {}],
    later: true,
  });
  expect(read.mark).toBe(AttentionMark.NEEDS_OWNER);
  expect(read.entries).toEqual([
    {
      id: "a",
      revision: 0,
      session: "",
      tabSession: "",
      host: "",
      projectIcon: null,
      projectColor: "",
      maker: "",
      title: "",
      kind: "question",
      detail: "",
      sinceMs: null,
      answers: [{ key: "retry", label: "Retry turn" }],
      answerTyped: false,
    },
  ]);
  expect(decodeAttention({ entries: [{ id: "b", kind: "failed" }] }).mark).toBe(
    AttentionMark.FAILED,
  );
  expect(read.available).toBe(true);
  expect(decodeAttention({ available: false, entries: [{ id: "a" }] })).toBe(
    UNAVAILABLE_ATTENTION,
  );
});

test("finished questions are separate from live waits and snoozed items stay reachable", () => {
  const attention = decodeAttention({
    reviews: [
      entry("orchard", {
        detail: "Proceed?",
        "project-icon": new Uint8Array([5]),
        "project-color": "#338844",
      }),
    ],
    "inbox-open": true,
  });
  expect(attention.entries).toHaveLength(0);
  expect(attention.inboxOpen).toBe(true);
  const [question] = attention.reviews;
  expect(question).toMatchObject({
    kind: "review",
    projectIcon: new Uint8Array([5]),
    projectColor: "#338844",
    answers: [],
  });
  expect(
    indicatorView({ entries: [question], snoozed: [], alwaysVisible: false }),
  ).toEqual({
    visible: true,
    count: 0,
    reviews: 1,
    mark: AttentionMark.NONE,
  });
  expect(
    indicatorView({
      entries: [],
      snoozed: [{ entry: question }],
      alwaysVisible: false,
    }).visible,
  ).toBe(true);
});

test("the indicator counts the entries, tinted by the mark, and hides when none", () => {
  const two = attention(entry("a"), entry("b", { kind: "failed" }));
  expect(indicatorView({ entries: two.entries, alwaysVisible: false })).toEqual(
    {
      visible: true,
      count: 2,
      reviews: 0,
      mark: AttentionMark.NEEDS_OWNER,
    },
  );
  const failed = decodeAttention({
    mark: "failed",
    entries: [entry("b", { kind: "failed" })],
  });
  expect(
    indicatorView({ entries: failed.entries, alwaysVisible: false }).mark,
  ).toBe(AttentionMark.FAILED);
  expect(indicatorView({ entries: [], alwaysVisible: false })).toEqual({
    visible: false,
    count: 0,
    reviews: 0,
    mark: AttentionMark.NONE,
  });
  expect(indicatorView({ entries: [], alwaysVisible: true }).visible).toBe(
    true,
  );
});

test("the indicator opens the first entry on left click and the menu on right click", () => {
  const two = attention(entry("z"), entry("a"));
  expect(indicatorClick(two, 1)).toEqual({
    open: two.entries[0],
    target: EntryTarget.SESSION_WINDOW,
  });
  expect(indicatorClick(two, 3)).toEqual({ toggleMenu: true });
  expect(indicatorClick(two, 2)).toEqual({
    open: two.entries[0],
    target: EntryTarget.QUAKE,
  });
  expect(indicatorClick(EMPTY_ATTENTION, 2)).toEqual({});
  expect(indicatorClick(EMPTY_ATTENTION, 1)).toEqual({});
  expect(indicatorClick(EMPTY_ATTENTION, 3)).toEqual({ toggleMenu: true });
});

test("the indicator cycles distinct tabs in inbox order on the focused host", () => {
  const pending = attention(
    entry("scratch-oak", { "tab-session": "oak" }),
    entry("elm"),
    entry("oak"),
    entry("remote", { session: "oak", host: "east" }),
  );
  const next = (session, host = "") =>
    indicatorClick(pending, 1, { session, host }).open.id;
  expect(next("elsewhere")).toBe("scratch-oak");
  expect(next("oak")).toBe("elm");
  expect(next("elm")).toBe("remote");
  expect(next("oak", "east")).toBe("scratch-oak");
  expect(indicatorClick(pending, 3, { session: "oak", host: "" })).toEqual({
    toggleMenu: true,
  });
  const one = attention(entry("oak"));
  expect(indicatorClick(one, 1, { session: "oak", host: "" }).open.id).toBe(
    "oak",
  );
});

test("menu rows and notifications name the session, host, and what it asks", () => {
  const read = attention(
    entry("a", { host: "gus" }),
    entry("q", { kind: "question", detail: "Which way?", answers: [] }),
    entry("f", {
      kind: "failed",
      detail: "overloaded",
      answers: [["retry", "Retry turn"]],
    }),
  );
  expect(read.entries.map(placeLabel)).toEqual(["a on gus", "q", "f"]);
  expect(read.entries.map(askLabel)).toEqual([
    "Asks to run just test",
    "Which way?",
    "Its turn failed: overloaded",
  ]);
  expect(notificationContent(read.entries[0])).toEqual({
    title: "Claude · a on gus",
    body: "Asks to run just test",
    actions: [
      { key: "allow-once", label: "Allow once" },
      { key: "deny", label: "Deny" },
      { key: "open", label: "Open" },
    ],
  });
  expect(
    notificationContent(read.entries[1]).actions.map((action) => action.key),
  ).toEqual(["open"]);
  expect(
    notificationContent(read.entries[2]).actions.map((action) => action.key),
  ).toEqual(["retry", "open"]);
  const options = attention(
    entry("o", { kind: "question", answers: [["option-0", "Shim"]] }),
  );
  expect(
    notificationContent(options.entries[0]).actions.map((action) => action.key),
  ).toEqual(["open"]);
});

test("each wait is notified once and withdrawn once it ends", () => {
  let notified = new Map();
  let seen = new Set();
  const apply = (entries) => {
    const plan = planNotifications({
      attention: decodeAttention({ entries }),
      notified,
      seen,
    });
    for (const id of plan.withdraw) {
      notified.delete(id);
    }
    for (const posted of plan.post) {
      notified.set(posted.id, {
        revision: posted.revision,
        answerTyped: posted.answerTyped,
      });
    }
    seen = plan.seen;
    return {
      post: plan.post.map((posted) => `${posted.id}@${posted.revision}`),
      withdraw: plan.withdraw,
    };
  };
  // A quake that predates this extension still says whether it shows the session, which no
  // longer holds a notification back or withdraws it.
  const a = [entry("a"), entry("b", { shown: true })];
  expect(apply(a)).toEqual({ post: ["a@1", "b@1"], withdraw: [] });
  expect(apply(a)).toEqual({ post: [], withdraw: [] });

  const aShown = [entry("a", { shown: true }), entry("b")];
  expect(apply(aShown)).toEqual({ post: [], withdraw: [] });

  const aAgain = [entry("a", { revision: 2 }), entry("b")];
  expect(apply(aAgain)).toEqual({ post: ["a@2"], withdraw: ["a"] });

  const aNext = [entry("a", { revision: 3 })];
  expect(apply(aNext)).toEqual({ post: ["a@3"], withdraw: ["b", "a"] });

  expect(apply([])).toEqual({ post: [], withdraw: ["a"] });
  notified = new Map();
  expect(apply(aNext)).toEqual({ post: [], withdraw: [] });
  seen.delete("a@3");
  expect(apply(aNext)).toEqual({ post: ["a@3"], withdraw: [] });
});

test("a typed answer updates its wait's notification in place to offer only Open", () => {
  const options = [
    ["option-0", "Shim"],
    ["allow-once", "Allow once"],
  ];
  const asked = entry("q", {
    kind: "question",
    detail: "Which way?",
    answers: options,
  });
  const typed = entry("q", {
    kind: "question",
    detail: "Which way?",
    answers: [],
    "answer-typed": true,
  });
  const [askedEntry] = attention(asked).entries;
  const [typedEntry] = attention(typed).entries;
  const notified = new Map([
    ["q", { revision: 1, answerTyped: askedEntry.answerTyped }],
  ]);
  const seen = new Set(["q@1"]);
  expect(
    planNotifications({ attention: attention(asked), notified, seen }),
  ).toEqual({ post: [], update: [], withdraw: [], seen });
  const plan = planNotifications({
    attention: attention(typed),
    notified,
    seen,
  });
  expect([plan.post, plan.withdraw]).toEqual([[], []]);
  expect(plan.update.map(waitKey)).toEqual(["q@1"]);
  expect(notificationContent(plan.update[0])).toEqual({
    title: "Claude · q",
    body: "Answer typed, dialog still open; finish it in its terminal",
    actions: [{ key: "open", label: "Open" }],
  });
  expect(askLabel(typedEntry)).toBe(
    "Answer typed, dialog still open; finish it in its terminal",
  );
  expect(
    notificationContent(
      attention(entry("p", { "answer-typed": true })).entries[0],
    ).actions,
  ).toEqual([{ key: "open", label: "Open" }]);
  notified.set("q", { revision: 1, answerTyped: typedEntry.answerTyped });
  expect(
    planNotifications({ attention: attention(typed), notified, seen }),
  ).toEqual({ post: [], update: [], withdraw: [], seen });
});

test("a quake that cannot say what waits leaves notifications as they are", () => {
  const notified = new Map([["a", { revision: 1, answerTyped: false }]]);
  const seen = new Set(["a@1"]);
  expect(
    planNotifications({ attention: UNAVAILABLE_ATTENTION, notified, seen }),
  ).toEqual({ post: [], update: [], withdraw: [], seen });
  expect(
    planNotifications({ attention: attention(entry("a")), notified, seen }),
  ).toEqual({ post: [], update: [], withdraw: [], seen: new Set(["a@1"]) });
});

test("seen waits are capped, keeping the current ones and the most recent others", () => {
  const earlier = Array.from({ length: SEEN_WAITS_MAX }, (_, index) =>
    waitKey({ id: `old-${index}`, revision: 1 }),
  );
  const { seen } = planNotifications({
    attention: attention(entry("a"), entry("old-0")),
    notified: new Map(),
    seen: new Set(earlier),
  });
  expect(seen.size).toBe(SEEN_WAITS_MAX);
  expect([...seen].slice(-2)).toEqual(["a@1", "old-0@1"]);
  expect(seen.has("old-1@1")).toBe(false);
  expect(seen.has("old-2@1")).toBe(true);
});

test("a click shows the entry in the session window, and a secondary click in the quake", () => {
  expect(entryTarget(1)).toBe(EntryTarget.SESSION_WINDOW);
  expect(entryTarget(2)).toBe(EntryTarget.SESSION_WINDOW);
  expect(entryTarget(null)).toBe(EntryTarget.SESSION_WINDOW);
  expect(entryTarget(3)).toBe(EntryTarget.QUAKE);
});

test("opening a session names it and its host as single arguments past field codes", () => {
  const launcher = "env MIMUX_CONFIG=/c.toml /bin/mimux-gui --port 7681";
  const [here] = attention(entry("atlas")).entries;
  expect(openSessionCommandline(launcher, here)).toBe(
    `${launcher} open 'atlas'`,
  );
  const [there] = attention(
    entry("x", { session: "it's 100% %U", host: "gus" }),
  ).entries;
  expect(openSessionCommandline(launcher, there)).toBe(
    `${launcher} open 'it'\\''s 100%% %%U' --host 'gus'`,
  );
});

test("a refused answer names the session and why", () => {
  const [atlas] = attention(entry("atlas", { host: "gus" })).entries;
  expect(refusalContent(atlas, "the agent's wait changed")).toEqual({
    title: "Couldn't answer",
    body: "atlas on gus: the agent's wait changed",
  });
  expect(refusalContent(atlas, "").body).toBe("atlas on gus");
});
