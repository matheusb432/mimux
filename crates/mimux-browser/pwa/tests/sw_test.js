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
const OLDER_BUILD = { commit: "7bdf1ff8", committedAt: 1795000000 };
const NEWER_BUILD = { commit: "582a071f", committedAt: 1795100000 };

function shellHtml(name) {
  return `<html><head><script type="module" src="/${name}-0123456789abcdef.js"></script></head></html>`;
}

function buildHeaders(build) {
  if (!build) return {};
  return {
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

function shellResponse(name, build) {
  return networkResponse(shellHtml(name), {
    "content-type": "text/html",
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

// Runs sw.js against an in-memory cache and a network whose `answer` maps each requested URL to
// a response, or to nothing for a box that does not answer.
function startWorker(answer) {
  const listeners = new Map();
  const caches = new MemoryCacheStorage();
  const requested = [];
  const fetch = async (input) => {
    const url = new URL(
      typeof input === "string" || input instanceof URL ? input : input.url,
      WORKER_ORIGIN,
    );
    requested.push(url.href);
    const response = answer(url);
    if (!response) throw new TypeError(`${url.origin} does not answer`);
    return response;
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
    setTimeout,
    clearTimeout,
  });

  async function dispatch(type, event) {
    const pending = [];
    let responded;
    listeners.get(type)({
      ...event,
      waitUntil: (promise) => pending.push(promise),
      respondWith: (promise) => {
        responded = promise;
      },
    });
    const response = await responded;
    await Promise.all(pending);
    return response;
  }

  return {
    caches,
    requested,
    async cacheNewestShell(data) {
      const replies = [];
      await dispatch("message", {
        data,
        ports: [{ postMessage: (reply) => replies.push(reply) }],
      });
      return replies;
    },
    navigate(path) {
      const request = {
        method: "GET",
        url: new URL(path, WORKER_ORIGIN).href,
        mode: "navigate",
        destination: "document",
      };
      return dispatch("fetch", { request });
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
      return shellResponse(box.name, box.build);
    return networkResponse(`${box.name} ${url.pathname}`, {
      "content-type": "text/javascript",
      "access-control-allow-origin": WORKER_ORIGIN,
    });
  };
}

async function workerHoldingTheOtherBoxsNewerBuild(tower) {
  const gus = { name: "gus", build: NEWER_BUILD };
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
  const worker = await workerHoldingTheOtherBoxsNewerBuild(undefined);

  const shell = await worker.heldShell();
  expect(await shell.text()).toBe(shellHtml("gus"));
  expect([...shell.headers.keys()].sort()).toEqual([
    "content-type",
    "x-mimux-build-commit",
    "x-mimux-build-committed-at",
  ]);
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
