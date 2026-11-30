(() => {
  const closed = Object.getOwnPropertyDescriptor(WebTransport.prototype, "closed").get;
  const losing = new WeakMap();
  let last;
  Object.defineProperty(WebTransport.prototype, "closed", {
    configurable: true,
    get() {
      if (!losing.has(this)) {
        const loss = Promise.withResolvers();
        losing.set(this, { loss, closed: Promise.race([closed.call(this), loss.promise]) });
      }
      last = losing.get(this);
      return last.closed;
    },
  });
  let hidden = false;
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    get: () => (hidden ? "hidden" : "visible"),
  });
  window.mimuxLossCheck = {
    lose: (message) => last.loss.reject(new Error(message)),
    setHidden: (value) => {
      hidden = value;
    },
    announce: () => document.dispatchEvent(new Event("visibilitychange")),
    settle: (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds)),
  };
})();
