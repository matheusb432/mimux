(() => {
  globalThis.mimuxTerminalPerformanceTrace?.stop();
  const hosts = Array.from(
    document.querySelectorAll('[data-testid="terminal-host"]'),
  ).filter((host) => host.__mimuxTerminal);
  if (!hosts.length) throw new Error("Open terminals before starting the trace");

  const started = performance.now();
  const events = [];
  const subscriptions = [];
  const metadata = {
    userAgent: navigator.userAgent,
    standalone: matchMedia("(display-mode: standalone)").matches,
    startedAt: new Date().toISOString(),
    terminals: hosts.length,
  };
  const sessions = hosts.map(() => ({
    inputs: 0,
    parses: 0,
    hiddenParses: 0,
    renders: 0,
  }));
  let stopped = false;
  let frame;
  let previous;
  let frameCount = 0;
  let frameGapMsMax = 0;
  let nextEvent = 0;
  let eventsOverwritten = 0;
  function record(kind, detail = {}) {
    if (stopped) return;
    const event = { milliseconds: performance.now() - started, kind, ...detail };
    if (events.length === 4000) {
      events[nextEvent] = event;
      nextEvent = (nextEvent + 1) % events.length;
      eventsOverwritten++;
    } else {
      events.push(event);
    }
  }
  for (const [session, host] of hosts.entries()) {
    const terminal = host.__mimuxTerminal;
    const counts = sessions[session];
    subscriptions.push(terminal.onData(() => {
      counts.inputs++;
      record("input", { session });
    }));
    subscriptions.push(terminal.onWriteParsed(() => {
      const active = host.dataset.terminalActive === "true";
      counts.parses++;
      if (!active) counts.hiddenParses++;
      record("parsed", { session, active });
    }));
    subscriptions.push(terminal.onRender(() => {
      counts.renders++;
      record("render", { session });
    }));
  }
  function observeFrame(now) {
    if (stopped) return;
    if (previous !== undefined) {
      const durationMs = now - previous;
      frameGapMsMax = Math.max(frameGapMsMax, durationMs);
      if (durationMs > 32) record("frame-gap", { durationMs });
    }
    previous = now;
    frameCount++;
    frame = requestAnimationFrame(observeFrame);
  }
  function visibility() {
    previous = undefined;
    record("visibility", { hidden: document.hidden });
  }
  function pointer(event) {
    record(event.type);
  }
  document.addEventListener("visibilitychange", visibility);
  document.addEventListener("pointerdown", pointer, true);
  document.addEventListener("pointerup", pointer, true);
  frame = requestAnimationFrame(observeFrame);
  const timeout = setTimeout(stop, 120000);
  let result;
  function stop() {
    if (stopped) return result;
    stopped = true;
    clearTimeout(timeout);
    cancelAnimationFrame(frame);
    for (const subscription of subscriptions) subscription.dispose();
    document.removeEventListener("visibilitychange", visibility);
    document.removeEventListener("pointerdown", pointer, true);
    document.removeEventListener("pointerup", pointer, true);
    result = {
      metadata,
      elapsedMs: performance.now() - started,
      frameCount,
      frameGapMsMax,
      sessions,
      events: [...events.slice(nextEvent), ...events.slice(0, nextEvent)],
      eventsOverwritten,
    };
    return result;
  }
  globalThis.mimuxTerminalPerformanceTrace = { stop };
  return "Recording mounted terminals for two minutes; call mimuxTerminalPerformanceTrace.stop() to export";
})();
