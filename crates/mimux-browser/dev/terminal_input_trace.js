(() => {
  globalThis.mimuxTerminalInputTrace?.stop();
  const host = document.querySelector(
    '[data-testid="terminal-host"][data-terminal-active="true"]',
  );
  const terminal = host?.__mimuxTerminal;
  const textarea = terminal?.textarea;
  if (!textarea) throw new Error("Open a terminal before starting the trace");

  const started = performance.now();
  const events = [];
  const listeners = [];
  const subscriptions = [];
  const metadata = {
    userAgent: navigator.userAgent,
    standalone: matchMedia("(display-mode: standalone)").matches,
    startedAt: new Date().toISOString(),
  };
  let stopped = false;
  function record(source, detail = {}) {
    if (stopped) return;
    if (events.length === 1000) events.shift();
    events.push({
      milliseconds: Math.round((performance.now() - started) * 10) / 10,
      source,
      textarea: textarea.value.slice(0, 128),
      selection: [textarea.selectionStart, textarea.selectionEnd],
      ...detail,
    });
  }
  for (
    const name of [
      "keydown",
      "keypress",
      "keyup",
      "beforeinput",
      "input",
      "compositionstart",
      "compositionupdate",
      "compositionend",
      "focus",
      "blur",
    ]
  ) {
    const listener = (event) => {
      record(name, {
        key: event.key,
        keyCode: event.keyCode,
        repeat: event.repeat,
        inputType: event.inputType,
        composing: event.isComposing,
        data: event.data?.slice(0, 128),
        trusted: event.isTrusted,
        prevented: event.defaultPrevented,
      });
      queueMicrotask(() =>
        record(`${name}:after`, {
          prevented: event.defaultPrevented,
        })
      );
    };
    textarea.addEventListener(name, listener, true);
    listeners.push([name, listener]);
  }
  subscriptions.push(
    terminal.onKey(({ key, domEvent }) =>
      record("xterm:onKey", {
        key,
        repeat: domEvent.repeat,
      })
    ),
  );
  subscriptions.push(terminal.onData((data) =>
    record("xterm:onData", {
      data: data.slice(0, 128),
    })
  ));
  const timeout = setTimeout(stop, 120000);
  function stop() {
    stopped = true;
    clearTimeout(timeout);
    for (const [name, listener] of listeners) {
      textarea.removeEventListener(name, listener, true);
    }
    for (const subscription of subscriptions) subscription.dispose();
    return { metadata, events };
  }
  globalThis.mimuxTerminalInputTrace = { stop };
  record("start");
  return "Recording for up to two minutes; call mimuxTerminalInputTrace.stop() to export";
})();
