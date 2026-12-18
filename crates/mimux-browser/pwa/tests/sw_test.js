import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const WORKER_SOURCE = readFileSync(
  new URL("../sw.js", import.meta.url),
  "utf8",
);
const WORKER_ORIGIN = "https://tower.example.ts.net";
const OTHER_BOX_ORIGIN = "https://gus.example.ts.net";
const CACHE_NEWEST_SHELL_MESSAGE = "mimux.cache-newest-shell";
const TAKE_SHELL_FALLBACKS_MESSAGE = "mimux.take-shell-fallbacks";
const OLDER_BUILD = { commit: "0123abcd", committedAt: 1795000000 };
const SHELL_CONTENT_SECURITY_POLICY = "default-src 'self'";
const NEWER_BUILD = { commit: "4567cdef", committedAt: 1795100000 };

// Trunk names a build file by its content's hash, in hexadecimal without leading zeros.
const BUILD_HASH = "0123456789abcdef";
const BUILD_HASH_WITHOUT_LEADING_ZERO = "123456789abcdef";

function scriptPath(name, hash = BUILD_HASH) {
  return `/${name}-${hash}.js`;
}

function shellHtml(name, hash = BUILD_HASH) {
  return `<html><head><script type="module" src="${scriptPath(name, hash)}"></script></head></html>`;
}

function buildHeaders(build) {
  if (!build) return {};
  return {
    ...(build.version === undefined
      ? {}
      : { "x-mimux-build-version": build.version }),
    "x-mimux-build-commit": build.commit,
    "x-mimux-build-committed-at": String(build.committedAt),
  };
}

// The worker reads a navigation's response type, which only the network sets.
function networkResponse(body, headers) {
  const response = new Response(body, { headers });
  Object.defineProperty(response, "type", { value: "basic" });
  return response;
}

function shellResponse(name, build, hash) {
  return networkResponse(shellHtml(name, hash), {
    "content-type": "text/html",
    "content-security-policy": SHELL_CONTENT_SECURITY_POLICY,
    "access-control-allow-origin": WORKER_ORIGIN,
    ...buildHeaders(build),
  });
}

class MemoryCache {
  entries = new Map();

  key(request) {
    return new URL(
      typeof request === "string" ? request : request.url,
      WORKER_ORIGIN,
    ).href;
  }

  async match(request) {
    return this.entries.get(this.key(request))?.clone();
  }

  async put(request, response) {
    this.entries.set(this.key(request), response.clone());
  }

  async keys() {
    return [...this.entries.keys()].map((url) => new Request(url));
  }

  async delete(request) {
    return this.entries.delete(this.key(request));
  }
}

class MemoryCacheStorage {
  named = new Map();

  async open(name) {
    if (!this.named.has(name)) this.named.set(name, new MemoryCache());
    return this.named.get(name);
  }

  async keys() {
    return [...this.named.keys()];
  }

  async delete(name) {
    return this.named.delete(name);
  }

  async match(request) {
    for (const cache of this.named.values()) {
      const response = await cache.match(request);
      if (response) return response;
    }
    return undefined;
  }
}

// Timers that fire only when a test lets their time pass.
class ManualClock {
  #timers = new Map();
  #timerId = 0;

  setTimeout = (callback) => {
    this.#timerId += 1;
    this.#timers.set(this.#timerId, callback);
    return this.#timerId;
  };

  clearTimeout = (timerId) => {
    this.#timers.delete(timerId);
  };

  get pending() {
    return this.#timers.size;
  }

  // Fires every pending timer, as if the longest of their delays had passed.
  elapse() {
    const due = [...this.#timers.values()];
    this.#timers.clear();
    for (const callback of due) callback();
  }
}

function nextTurn() {
  return new Promise((resolve) => setImmediate(resolve));
}

const TURNS_MAX = 100;

async function turnsUntil(condition) {
  for (let turn = 0; turn < TURNS_MAX; turn += 1) {
    if (condition()) return;
    await nextTurn();
  }
  throw new Error("the worker never reached the awaited state");
}

// Runs sw.js against an in-memory cache, a manual clock, and a network whose `answer` maps each
// requested URL to a response, to nothing for a box that does not answer, or to a promise of
// either for one that answers late or never; an aborted request fails at once.
function startWorker(answer) {
  const listeners = new Map();
  const caches = new MemoryCacheStorage();
  const clock = new ManualClock();
  const requested = [];
  const fetch = (input, init) => {
    const url = new URL(
      typeof input === "string" || input instanceof URL ? input : input.url,
      WORKER_ORIGIN,
    );
    requested.push(url.href);
    return new Promise((resolve, reject) => {
      const signal = init?.signal;
      if (signal?.aborted) return reject(signal.reason);
      signal?.addEventListener("abort", () => reject(signal.reason), {
        once: true,
      });
      Promise.resolve(answer(url)).then((response) =>
        response
          ? resolve(response)
          : reject(new TypeError(`${url.origin} does not answer`)),
      );
    });
  };
  const self = {
    location: new URL("/sw.js", WORKER_ORIGIN),
    addEventListener: (type, listener) => listeners.set(type, listener),
    skipWaiting: async () => undefined,
    clients: { claim: async () => undefined, matchAll: async () => [] },
    registration: {},
  };
  vm.runInNewContext(WORKER_SOURCE, {
    self,
    caches,
    fetch,
    Response,
    Request,
    Headers,
    URL,
    AbortController,
    setTimeout: clock.setTimeout,
    clearTimeout: clock.clearTimeout,
  });

  // Resolves to the event's response and, separately, the work it extends its lifetime for.
  function dispatch(type, event) {
    const pending = [];
    let responded;
    listeners.get(type)({
      ...event,
      waitUntil: (promise) => pending.push(promise),
      respondWith: (promise) => {
        responded = promise;
      },
    });
    return {
      response: Promise.resolve(responded),
      background: Promise.all(pending),
    };
  }

  function startNavigation(path) {
    const request = {
      method: "GET",
      url: new URL(path, WORKER_ORIGIN).href,
      mode: "navigate",
      destination: "document",
    };
    return dispatch("fetch", { request });
  }

  return {
    caches,
    clock,
    requested,
    async install() {
      await dispatch("install", {}).background;
    },
    async cacheNewestShell(data) {
      const replies = [];
      await dispatch("message", {
        data,
        ports: [{ postMessage: (reply) => replies.push(reply) }],
      }).background;
      return replies;
    },
    startNavigation,
    async navigate(path) {
      const navigation = startNavigation(path);
      const response = await navigation.response;
      await navigation.background;
      return response;
    },
    // The page's request for one of the files its shell loads.
    load(path) {
      const request = {
        method: "GET",
        url: new URL(path, WORKER_ORIGIN).href,
        mode: "cors",
        destination: "script",
      };
      return dispatch("fetch", { request }).response;
    },
    async heldShell() {
      return caches.match("/index.html");
    },
  };
}

// Every box answers its shell for the shell and client routes and, for any other path, a body
// naming the box and the path.
function workspace({ tower, gus }) {
  return (url) => {
    const box = { [WORKER_ORIGIN]: tower, [OTHER_BOX_ORIGIN]: gus }[url.origin];
    if (!box) return undefined;
    if (url.pathname === "/index.html" || !url.pathname.includes("."))
      return shellResponse(box.name, box.build, box.hash);
    return networkResponse(`${box.name} ${url.pathname}`, {
      "content-type": "text/javascript",
      "access-control-allow-origin": WORKER_ORIGIN,
    });
  };
}

async function workerHoldingTheOtherBoxsNewerBuild(tower, build = NEWER_BUILD) {
  const gus = { name: "gus", build };
  let boxes = { tower: undefined, gus };
  const worker = startWorker((url) => workspace(boxes)(url));
  expect(
    await worker.cacheNewestShell({
      type: CACHE_NEWEST_SHELL_MESSAGE,
      origin: OTHER_BOX_ORIGIN,
    }),
  ).toEqual([true]);
  boxes = { tower, gus };
  return worker;
}

test("update app stores another box's client under this origin while the serving box is offline", async () => {
  const worker = await workerHoldingTheOtherBoxsNewerBuild(undefined, {
    ...NEWER_BUILD,
    version: "1.2.3",
  });

  const shell = await worker.heldShell();
  expect(await shell.text()).toBe(shellHtml("gus"));
  expect([...shell.headers.keys()].sort()).toEqual([
    "content-security-policy",
    "content-type",
    "x-mimux-build-commit",
    "x-mimux-build-committed-at",
    "x-mimux-build-version",
  ]);
  expect(shell.headers.get("x-mimux-build-version")).toBe("1.2.3");
  expect(shell.headers.get("content-security-policy")).toBe(
    SHELL_CONTENT_SECURITY_POLICY,
  );
  const script = await worker.caches.match("/gus-0123456789abcdef.js");
  expect(await script.text()).toBe("gus /gus-0123456789abcdef.js");
  const xterm = await worker.caches.match("/xterm/xterm.js");
  expect(await xterm.text()).toBe("gus /xterm/xterm.js");
  expect(
    worker.requested.every((url) => url.startsWith(OTHER_BOX_ORIGIN)),
  ).toBe(true);
});

test("the serving box's older build neither starts nor replaces the newer client", async () => {
  const worker = await workerHoldingTheOtherBoxsNewerBuild({
    name: "tower",
    build: OLDER_BUILD,
  });

  const started = await worker.navigate("/projects/wrk/terminal");

  expect(await started.text()).toBe(shellHtml("gus"));
  expect(await (await worker.heldShell()).text()).toBe(shellHtml("gus"));
  expect(await worker.cacheNewestShell(CACHE_NEWEST_SHELL_MESSAGE)).toEqual([
    true,
  ]);
  expect(await (await worker.heldShell()).text()).toBe(shellHtml("gus"));
});

test("a backdated release stays cached across a return to a legacy or lower version", async () => {
  for (const [version, held] of [
    [undefined, "0.38.0"],
    ["0.9.0", "0.38.0"],
    ["0.38.0-rc.1", "0.38.0"],
    ["0.38.0-rc.2", "0.38.0-rc.10"],
    ["0.38.0-rc.10", "0.38.0-rc.10.1"],
    ["0.38.0-10", "0.38.0-alpha"],
  ]) {
    const worker = await workerHoldingTheOtherBoxsNewerBuild(
      { name: "tower", build: { ...NEWER_BUILD, version } },
      { ...OLDER_BUILD, version: held },
    );
    expect(await (await worker.navigate("/")).text()).toBe(shellHtml("gus"));
    await worker.cacheNewestShell(CACHE_NEWEST_SHELL_MESSAGE);
    expect(await (await worker.heldShell()).text()).toBe(shellHtml("gus"));
  }
});

test("an invalid shell identity cannot pin the cache to an apparent future release", async () => {
  for (const invalid of [
    { commit: "unknown" },
    { committedAt: "99999999999999999999" },
    { version: "99.01.0" },
  ]) {
    const worker = await workerHoldingTheOtherBoxsNewerBuild(
      { name: "tower", build: { ...OLDER_BUILD, version: "1.0.0" } },
      { ...NEWER_BUILD, version: "99.0.0", ...invalid },
    );
    expect(await (await worker.navigate("/")).text()).toBe(shellHtml("tower"));
  }
});

test("a higher version replaces a later commit and equal versions use commit time", async () => {
  const tower = {
    name: "tower",
    build: { ...OLDER_BUILD, version: "0.38.0+z" },
  };
  const worker = await workerHoldingTheOtherBoxsNewerBuild(tower);
  expect(await (await worker.navigate("/")).text()).toBe(shellHtml("tower"));
  tower.build = { ...NEWER_BUILD, version: "0.38.0+a" };
  tower.name = "updated";
  expect(await (await worker.navigate("/")).text()).toBe(shellHtml("updated"));
});

test("a newer or unordered build from the serving box replaces the held client", async () => {
  for (const build of [
    { commit: "c0ffee00", committedAt: 1795200000 },
    undefined,
  ]) {
    const worker = await workerHoldingTheOtherBoxsNewerBuild({
      name: "tower",
      build,
    });

    const started = await worker.navigate("/");

    expect(await started.text()).toBe(shellHtml("tower"));
    expect(await (await worker.heldShell()).text()).toBe(shellHtml("tower"));
  }
});

test("an update cannot fetch a remote client over plain HTTP", async () => {
  const worker = startWorker(() => shellResponse("other"));
  expect(
    await worker.cacheNewestShell({
      type: CACHE_NEWEST_SHELL_MESSAGE,
      origin: "http://192.0.2.8:7682",
    }),
  ).toEqual([]);
  expect(worker.requested).toEqual([]);
});

test("a box that does not answer leaves the held client and reports the failure", async () => {
  const worker = await workerHoldingTheOtherBoxsNewerBuild(undefined);

  expect(
    await worker.cacheNewestShell({
      type: CACHE_NEWEST_SHELL_MESSAGE,
      origin: WORKER_ORIGIN,
    }),
  ).toEqual([false]);
  expect(
    await worker.cacheNewestShell({
      type: CACHE_NEWEST_SHELL_MESSAGE,
      origin: "javascript:alert(1)",
    }),
  ).toEqual([]);
  expect(await (await worker.heldShell()).text()).toBe(shellHtml("gus"));
});

test("a slow launch without a held shell waits for the server", async () => {
  const serverShell = Promise.withResolvers();
  const worker = startWorker((url) =>
    url.pathname === "/"
      ? serverShell.promise
      : workspace({ tower: { name: "tower" } })(url),
  );

  const launch = worker.startNavigation("/");
  await nextTurn();
  worker.clock.elapse();
  await nextTurn();
  serverShell.resolve(shellResponse("tower"));

  expect(await (await launch.response).text()).toBe(shellHtml("tower"));
});

test("a slow launch with a held shell starts it after the navigation timeout", async () => {
  const worker = startWorker((url) =>
    url.pathname === "/"
      ? new Promise(() => undefined)
      : workspace({ tower: { name: "tower" } })(url),
  );
  await worker.install();

  const launch = worker.startNavigation("/");
  await turnsUntil(() => worker.clock.pending > 0);
  worker.clock.elapse();

  expect(await (await launch.response).text()).toBe(shellHtml("tower"));
});

test("an update whose build file does not arrive leaves the previous client able to start offline", async () => {
  let tower = { name: "tower" };
  let reachable = true;
  const worker = startWorker((url) => {
    if (!reachable || url.pathname === scriptPath("tower-next"))
      return undefined;
    return workspace({ tower })(url);
  });
  await worker.install();
  tower = { name: "tower-next" };

  const updated = await worker.navigate("/");
  reachable = false;
  const offline = worker.startNavigation("/");

  expect(await updated.text()).toBe(shellHtml("tower-next"));
  expect(await (await offline.response).text()).toBe(shellHtml("tower"));
  const script = await worker.load(scriptPath("tower"));
  expect(await script.text()).toBe(`tower ${scriptPath("tower")}`);
});

test("an update keeps the previous client until the new build is cached, downloading the page's file once", async () => {
  for (const hash of [BUILD_HASH, BUILD_HASH_WITHOUT_LEADING_ZERO]) {
    let tower = { name: "tower" };
    const nextScript = scriptPath("tower-next", hash);
    const scriptArrives = Promise.withResolvers();
    const worker = startWorker((url) =>
      url.pathname === nextScript
        ? scriptArrives.promise.then(() => workspace({ tower })(url))
        : workspace({ tower })(url),
    );
    await worker.install();
    tower = { name: "tower-next", hash };

    const launch = worker.startNavigation("/");
    expect(await (await launch.response).text()).toBe(
      shellHtml("tower-next", hash),
    );
    const pageScript = worker.load(nextScript);
    await nextTurn();
    expect(await (await worker.heldShell()).text()).toBe(shellHtml("tower"));
    scriptArrives.resolve();

    expect(await (await pageScript).text()).toBe(`tower-next ${nextScript}`);
    await launch.background;
    expect(await (await worker.heldShell()).text()).toBe(
      shellHtml("tower-next", hash),
    );
    expect(await worker.caches.match(scriptPath("tower"))).toBeUndefined();
    expect(
      worker.requested.filter((url) => url.endsWith(nextScript)),
    ).toHaveLength(1);
  }
});

test("an update stops waiting for a box that stops answering, and the next update runs", async () => {
  let tower = { name: "tower" };
  let scriptAnswers = false;
  const worker = startWorker((url) =>
    url.pathname === scriptPath("tower-next") && !scriptAnswers
      ? new Promise(() => undefined)
      : workspace({ tower })(url),
  );
  await worker.install();
  tower = { name: "tower-next" };

  const launch = worker.startNavigation("/");
  await launch.response;
  await turnsUntil(() =>
    worker.requested.some((url) => url.endsWith(scriptPath("tower-next"))),
  );
  worker.clock.elapse();
  await launch.background;
  expect(await (await worker.heldShell()).text()).toBe(shellHtml("tower"));

  scriptAnswers = true;
  expect(await worker.cacheNewestShell(CACHE_NEWEST_SHELL_MESSAGE)).toEqual([
    true,
  ]);
  expect(await (await worker.heldShell()).text()).toBe(shellHtml("tower-next"));
});

test("a launch the serving box does not answer starts the held client and tells the page once", async () => {
  let reachable = true;
  const worker = startWorker((url) =>
    reachable ? workspace({ tower: { name: "tower" } })(url) : undefined,
  );
  await worker.install();
  reachable = false;

  const launch = worker.startNavigation("/");

  expect(await (await launch.response).text()).toBe(shellHtml("tower"));
  await nextTurn();
  const [fallbacks] = await worker.cacheNewestShell(
    TAKE_SHELL_FALLBACKS_MESSAGE,
  );
  expect(fallbacks.map((fallback) => fallback.cause)).toEqual(["unreachable"]);
  expect(typeof fallbacks[0].at).toBe("number");
  expect(await worker.cacheNewestShell(TAKE_SHELL_FALLBACKS_MESSAGE)).toEqual([
    [],
  ]);
});
