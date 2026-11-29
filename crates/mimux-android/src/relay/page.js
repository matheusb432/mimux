"use strict";
(() => {
  const computers = document.getElementById("computers");
  const message = document.getElementById("message");
  const unanswered = document.body.dataset.unanswered;
  const refreshMilliseconds = Number(document.body.dataset.refreshMs);
  let shownCards = null;
  let refreshing = false;

  const say = (text) => {
    message.textContent = text;
    message.hidden = !text;
  };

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
  setInterval(refresh, refreshMilliseconds);
})();
