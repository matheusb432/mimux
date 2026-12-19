import { waitKey } from "./attention.js";

// A new wait arriving in a previously working tab still gets its own banner.
export function quietWhileAnswering({
  entries,
  seen,
  menuOpen,
  inboxOpen,
  quakeFocused,
  focusedTab,
}) {
  return Boolean(
    menuOpen ||
    (inboxOpen && quakeFocused) ||
    entries.some(
      (entry) =>
        entry.host === focusedTab?.host &&
        entry.tabSession === focusedTab.session &&
        seen.has(waitKey(entry)),
    ),
  );
}

/** Keep one updating summary for arrivals during a visit. On leaving, a lone
 * remaining wait gets its usual actions, and several share a single banner. */
export function delivery({ entries, post, quiet, summary }) {
  const grouped = new Set(summary?.entries.map(waitKey));
  const collect = quiet && post.length > 0;
  if (collect) {
    for (const entry of post) {
      grouped.add(waitKey(entry));
    }
  }
  const remaining = entries.filter((entry) => grouped.has(waitKey(entry)));
  if (!quiet && summary?.quiet && remaining.length === 1) {
    return { post: [...remaining, ...post], summary: null };
  }
  return {
    post: collect ? [] : post,
    summary: remaining.length
      ? { entries: remaining, quiet: collect || (quiet && summary.quiet) }
      : null,
  };
}
