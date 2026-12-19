// What Mimux Shell shows of the agents that need the owner, from the quake's `Attention`: the top
// bar's count, tint, and menu, which notifications go out and which are withdrawn, which window a
// click on a row or notification shows the session in.
// `attention.js` carries these out.

/** The most urgent mark among the entries, which tints the indicator. */
export const AttentionMark = Object.freeze({
  NONE: "none",
  NEEDS_OWNER: "needs-owner",
  FAILED: "failed",
});

/** Nothing needs the owner. */
export const EMPTY_ATTENTION = Object.freeze({
  mark: AttentionMark.NONE,
  entries: Object.freeze([]),
  reviews: Object.freeze([]),
  inboxOpen: false,
  available: true,
});

/** The quake cannot say what needs the owner, as while it runs without its server or is absent. */
export const UNAVAILABLE_ATTENTION = Object.freeze({
  mark: AttentionMark.NONE,
  entries: Object.freeze([]),
  reviews: Object.freeze([]),
  inboxOpen: false,
  available: false,
});

/** Where choosing a menu row or notification shows its agent's session. */
export const EntryTarget = Object.freeze({
  SESSION_WINDOW: "session-window",
  QUAKE: "quake",
});

/** Pointer buttons as Clutter numbers them. */
const PRIMARY_BUTTON = 1;
const MIDDLE_BUTTON = 2;
const SECONDARY_BUTTON = 3;

/** The answers a notification offers as buttons, besides Open. */
const NOTIFIED_ANSWERS = ["allow-once", "deny", "retry"];
/** How many waits stay remembered as notified, past those the quake lists now. */
export const SEEN_WAITS_MAX = 256;

function text(value) {
  return typeof value === "string" ? value : "";
}

function decodeEntry(entry) {
  if (typeof entry?.id !== "string" || entry.id === "") {
    return null;
  }
  const answers = Array.isArray(entry.answers)
    ? entry.answers
        .filter(
          (answer) =>
            Array.isArray(answer) &&
            typeof answer[0] === "string" &&
            typeof answer[1] === "string",
        )
        .map(([key, label]) => ({ key, label }))
    : [];
  return {
    id: entry.id,
    revision: typeof entry.revision === "number" ? entry.revision : 0,
    session: text(entry.session),
    tabSession: text(entry["tab-session"]) || text(entry.session),
    host: text(entry.host),
    projectIcon:
      entry["project-icon"] instanceof Uint8Array
        ? entry["project-icon"]
        : null,
    projectColor: text(entry["project-color"]),
    maker: text(entry.maker),
    title: text(entry.title),
    kind: ["permission", "question", "failed"].includes(entry.kind)
      ? entry.kind
      : "question",
    detail: text(entry.detail),
    sinceMs: typeof entry["since-ms"] === "number" ? entry["since-ms"] : null,
    answers,
    answerTyped: entry["answer-typed"] === true,
  };
}

/**
 * Reads `Attention` as `recursiveUnpack` gives it. A missing or malformed key reads as its
 * default, unknown keys are ignored, and an entry without an id is dropped, so an older or newer
 * quake still reads; a quake that predates `available` reads as available.
 */
export function decodeAttention(unpacked) {
  if (unpacked?.available === false) {
    return UNAVAILABLE_ATTENTION;
  }
  const entries = Array.isArray(unpacked?.entries)
    ? unpacked.entries.map(decodeEntry).filter((entry) => entry !== null)
    : [];
  const reviews = Array.isArray(unpacked?.reviews)
    ? unpacked.reviews
        .map(decodeEntry)
        .filter(Boolean)
        .map((entry) => ({ ...entry, kind: "review", answers: [] }))
    : [];
  const inboxOpen = unpacked?.["inbox-open"] === true;
  if (!entries.length && !reviews.length && !inboxOpen) {
    return EMPTY_ATTENTION;
  }
  const mark = [AttentionMark.NEEDS_OWNER, AttentionMark.FAILED].includes(
    unpacked.mark,
  )
    ? unpacked.mark
    : entries.some((entry) => entry.kind !== "failed")
      ? AttentionMark.NEEDS_OWNER
      : AttentionMark.FAILED;
  return {
    mark: entries.length ? mark : AttentionMark.NONE,
    entries,
    reviews,
    inboxOpen,
    available: true,
  };
}

/** Recompute urgency after snoozing, keeping completed questions out of the live count. */
export function indicatorView({ entries, snoozed = [], alwaysVisible }) {
  const reviews = entries.filter((entry) => entry.kind === "review").length;
  const count = entries.length - reviews;
  return {
    visible: entries.length > 0 || snoozed.length > 0 || alwaysVisible,
    count,
    reviews,
    mark:
      count === 0
        ? AttentionMark.NONE
        : entries.some(
              (entry) => entry.kind !== "failed" && entry.kind !== "review",
            )
          ? AttentionMark.NEEDS_OWNER
          : AttentionMark.FAILED,
  };
}

/** Multiple agents, including scratch companions, can share a single tab. */
export function indicatorEntry({ entries }, focusedTab) {
  if (!focusedTab) {
    return entries[0];
  }
  const seen = new Set();
  let takeNext = false;
  for (const entry of entries) {
    const key = JSON.stringify([entry.host, entry.tabSession]);
    if (seen.has(key)) {
      continue;
    }
    if (takeNext) {
      return entry;
    }
    seen.add(key);
    takeNext =
      entry.host === focusedTab.host && entry.tabSession === focusedTab.session;
  }
  return entries[0];
}

export function indicatorClick(attention, button, focusedTab) {
  if (button === SECONDARY_BUTTON) {
    return { toggleMenu: true };
  }
  if (button === MIDDLE_BUTTON && attention.entries.length) {
    return { open: attention.entries[0], target: EntryTarget.QUAKE };
  }
  if (button === PRIMARY_BUTTON && attention.entries.length) {
    return {
      open: indicatorEntry(attention, focusedTab),
      target: EntryTarget.SESSION_WINDOW,
    };
  }
  return {};
}

/** Where an entry's session runs, as its menu row and notification name it. */
export function placeLabel(entry) {
  return entry.host === ""
    ? entry.session
    : `${entry.session} on ${entry.host}`;
}

/** What an entry asks, in a line. */
export function askLabel(entry) {
  if (entry.answerTyped) {
    return "Answer typed, dialog still open; finish it in its terminal";
  }
  switch (entry.kind) {
    case "permission":
      return entry.detail === ""
        ? "Asks for permission"
        : `Asks to run ${entry.detail}`;
    case "failed":
      return entry.detail === ""
        ? "Its turn failed"
        : `Its turn failed: ${entry.detail}`;
    default:
      return entry.detail === "" ? "Waits for you" : entry.detail;
  }
}

/**
 * A notification for `entry`: its title and body, and its buttons, each an answer the entry
 * offers among Allow once, Deny, and Retry, then Open, which shows its session as clicking the
 * notification does. An entry whose answer was typed into its still open dialog offers only Open.
 */
export function notificationContent(entry) {
  const answers = entry.answerTyped
    ? []
    : entry.answers.filter((answer) => NOTIFIED_ANSWERS.includes(answer.key));
  const maker = entry.maker === "" ? "An agent" : entry.maker;
  return {
    title: `${maker} · ${placeLabel(entry)}`,
    body: askLabel(entry),
    actions: [...answers, { key: "open", label: "Open" }],
  };
}

/** Names one wait of one agent, which gets at most one notification. */
export function waitKey(entry) {
  return `${entry.id}@${entry.revision}`;
}

/**
 * Which notifications to post, update, and withdraw, given `attention` now, `notified`, a map
 * from an entry's id to the `revision` and `answerTyped` its notification shows, and `seen`, the
 * waits already posted or passed over, oldest first. Each wait is notified once, whichever window
 * shows its session; a notification is withdrawn once its wait ended, and updated in place,
 * without a new banner, once an answer was typed into its wait's dialog, which usually closes
 * within a second, so it stops offering answers. While the quake cannot say what needs the owner,
 * nothing changes, so its return does not notify again. Returns the waits to remember as seen: the current ones last, after the most
 * recent others, up to `SEEN_WAITS_MAX` in all unless more are current.
 */
export function planNotifications({ attention, notified, seen }) {
  if (!attention.available) {
    return { post: [], update: [], withdraw: [], seen };
  }
  const { entries } = attention;
  const post = [];
  const update = [];
  const withdraw = [];
  const currentKeys = new Set(entries.map(waitKey));
  const earlier = [...seen].filter((key) => !currentKeys.has(key));
  const nextSeen = new Set([
    ...earlier.slice(
      Math.max(0, earlier.length + currentKeys.size - SEEN_WAITS_MAX),
    ),
    ...currentKeys,
  ]);
  const current = new Map(entries.map((entry) => [entry.id, entry]));
  for (const [id, posted] of notified) {
    const entry = current.get(id);
    if (entry === undefined || entry.revision !== posted.revision) {
      withdraw.push(id);
    } else if (entry.answerTyped !== posted.answerTyped) {
      update.push(entry);
    }
  }
  for (const entry of entries) {
    if (seen.has(waitKey(entry))) {
      continue;
    }
    post.push(entry);
  }
  return { post, update, withdraw, seen: nextSeen };
}

/**
 * Where a click with pointer `button` shows an entry: the secondary button's shows the quake, and
 * any other click, or a key with `button` null, the session window.
 */
export function entryTarget(button) {
  return button === SECONDARY_BUTTON
    ? EntryTarget.QUAKE
    : EntryTarget.SESSION_WINDOW;
}

/** Quotes `argument` as one argument in a desktop entry's command line, past its field codes. */
function desktopArgument(argument) {
  return `'${argument.replaceAll("%", "%%").replaceAll("'", "'\\''")}'`;
}

/**
 * The command line that shows `entry`'s session through the session window's launcher command
 * line, `windowCommandline`, as `mimux-gui open` does.
 */
export function openSessionCommandline(windowCommandline, entry) {
  const open = `${windowCommandline} open ${desktopArgument(entry.session)}`;
  return entry.host === ""
    ? open
    : `${open} --host ${desktopArgument(entry.host)}`;
}

/** What a notification says when the quake refused its answer to `entry`. */
export function refusalContent(entry, reason) {
  return {
    title: "Couldn't answer",
    body: reason === "" ? placeLabel(entry) : `${placeLabel(entry)}: ${reason}`,
  };
}
