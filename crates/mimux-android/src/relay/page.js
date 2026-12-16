"use strict";
(() => {
  const computers = document.getElementById("computers");
  const message = document.getElementById("message");
  const unanswered = document.body.dataset.unanswered;
  const refreshMilliseconds = Number(document.body.dataset.refreshMs);
  const checkingMilliseconds = Number(document.body.dataset.checkingMs);
  let refreshTimer;
  let shownCards = null;
  let refreshing = false;

  const say = (text) => {
    message.textContent = text;
    message.hidden = !text;
  };

  function scheduleRefresh() {
    clearTimeout(refreshTimer);
    if (document.hidden) return;
    const checking = computers.querySelector('[aria-busy="true"]');
    refreshTimer = setTimeout(refresh, checking ? checkingMilliseconds : refreshMilliseconds);
  }

  async function refresh() {
    if (document.hidden || refreshing) return;
    refreshing = true;
    try {
      const response = await fetch("/computers", { cache: "no-store" });
      if (!response.ok) throw new Error(String(response.status));
      const cards = await response.text();
      if (cards !== shownCards) {
        computers.innerHTML = cards;
        shownCards = cards;
      }
      if (message.textContent === unanswered) say("");
    } catch {
      say(unanswered);
    } finally {
      refreshing = false;
      scheduleRefresh();
    }
  }

  computers.addEventListener("click", async (event) => {
    const button = event.target.closest("button[data-wake]");
    if (!button || button.disabled) return;
    button.disabled = true;
    say("");
    try {
      const response = await fetch(
        "/computers/" + encodeURIComponent(button.dataset.wake) + "/wake",
        { method: "POST", cache: "no-store" },
      );
      if (!response.ok) say(await response.text());
    } catch {
      say(unanswered);
    }
    shownCards = null;
    await refresh();
  });

  document.addEventListener("visibilitychange", refresh);
  scheduleRefresh();
})();
