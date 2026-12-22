const CACHE_VERSION = '2026-12-21-first-release';
const SHELL_CACHE = `mimux-shell-${CACHE_VERSION}`;
const FILE_ICON_CACHE_VERSION = 'catppuccin-1.26.0-material-5.38.1-catalog-1';
const FILE_ICON_CACHE = `mimux-file-icons-${FILE_ICON_CACHE_VERSION}`;
const FILE_ICON_PATH_PREFIX = '/file-icons/';
const STATIC_SHELL = [
  '/',
  '/index.html',
  '/manifest.webmanifest',
  '/app-icon.svg',
  '/app-start.js',
  '/pwa-register.js',
  '/preview-window.js',
  '/audio-session.js',
  '/xterm/xterm.css',
  '/xterm/xterm.js',
  '/xterm/addon-fit.js',
  '/kitty-images.js',
  '/icons/apple-touch-icon.png',
  '/icons/icon-192.png',
  '/icons/icon-512.png',
  '/fonts/maple-mono-regular.woff2',
  '/fonts/maple-mono-medium.woff2',
  '/fonts/maple-mono-bold.woff2',
  '/fonts/inter-latin.woff2',
];
// A reachable server returns the small shell well within this; past it the held shell starts
// the app, which draws its saved workspace, and the shell check below reloads it if the server
// later returns a different one.
const NAVIGATION_TIMEOUT_MS = 1000;
const SHELL_RECOVERY_INTERVAL_MS = 1000;
const SHELL_RECOVERY_ATTEMPTS_MAX = 30;
// Bounds each download the worker makes from a box, or waits on, so a box that stops answering
// cannot hold shell updates; sized, like the page's wait for the worker to cache a shell, for the
// client's build over a slow cellular link.
const BOX_FETCH_TIMEOUT_MS = 120_000;

function shellAssets(html) {
  const assets = new Set(STATIC_SHELL);
  for (const match of html.matchAll(/\b(?:href|src)=["'](\/[^"']+\.(?:css|js|wasm))["']/g)) {
    assets.add(match[1]);
  }
  return assets;
}

// The server names a shell's build in these headers, which a build without a recorded commit,
// such as a development build, leaves out.
const BUILD_VERSION_HEADER = 'x-mimux-build-version';
const BUILD_COMMIT_HEADER = 'x-mimux-build-commit';
const BUILD_COMMITTED_AT_HEADER = 'x-mimux-build-committed-at';
// A held shell keeps its content security policy, so a page started from it is restricted as one
// the server sent.
const LOCAL_RESPONSE_HEADERS = [
  'content-type',
  'content-security-policy',
  BUILD_VERSION_HEADER,
  BUILD_COMMIT_HEADER,
  BUILD_COMMITTED_AT_HEADER,
];

function shellBuild(response) {
  const version = response.headers.get(BUILD_VERSION_HEADER);
  const commit = response.headers.get(BUILD_COMMIT_HEADER);
  const committedAt = response.headers.get(BUILD_COMMITTED_AT_HEADER);
  if (!/^[0-9a-f]{4,40}$/.test(commit ?? '') || !/^-?\d+$/.test(committedAt ?? '')) return null;
  const committedAtUnixSeconds = Number(committedAt);
  if (!Number.isSafeInteger(committedAtUnixSeconds)) return null;
  const precedence = version === null ? null : versionPrecedence(version);
  if (version !== null && precedence === null) return null;
  return { precedence, commit, committedAtUnixSeconds };
}

// The worker chooses a shell before the Rust client loads. Match BuildIdentity::order_against,
// including SemVer prerelease precedence and ignoring build metadata.
function versionPrecedence(version) {
  const match = /^(\d+\.\d+\.\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/.exec(version);
  if (!match) return null;
  const core = match[1].split('.');
  const prerelease = match[2]?.split('.') ?? [];
  if ([...core, ...prerelease].some(part => !part || /^0\d+$/.test(part))) return null;
  return { core, prerelease };
}

function compareIdentifiers(left, right) {
  if (left === right) return 0;
  const leftNumeric = /^\d+$/.test(left);
  const rightNumeric = /^\d+$/.test(right);
  if (leftNumeric !== rightNumeric) return leftNumeric ? -1 : 1;
  if (leftNumeric && left.length !== right.length) return left.length - right.length;
  return left < right ? -1 : 1;
}

function compareVersions(left, right) {
  if (left === right) return 0;
  if (left === null) return -1;
  if (right === null) return 1;
  for (let i = 0; i < left.core.length; i++) {
    const order = compareIdentifiers(left.core[i], right.core[i]);
    if (order) return order;
  }
  const a = left.prerelease;
  const b = right.prerelease;
  if (!a.length || !b.length) return b.length - a.length;
  for (let i = 0; i < Math.min(a.length, b.length); i++) {
    const order = compareIdentifiers(a[i], b[i]);
    if (order) return order;
  }
  return a.length - b.length;
}

function isOlderBuild(candidate, held) {
  if (candidate === null || held === null) return false;
  const order = compareVersions(candidate.precedence, held.precedence);
  if (order) return order < 0;
  return candidate.commit !== held.commit
    && candidate.committedAtUnixSeconds < held.committedAtUnixSeconds;
}

async function heldShell() {
  const cache = await caches.open(SHELL_CACHE);
  return cache.match('/index.html');
}

async function holdsNewerShellThan(candidate) {
  const held = await heldShell();
  return held !== undefined && isOlderBuild(shellBuild(candidate), shellBuild(held));
}

// A response from another box carries that box's URL, against which a script resolves its
// relative URLs, such as its wasm module's; rebuilt, it is this origin's own.
async function localResponse(response) {
  const headers = new Headers();
  for (const name of LOCAL_RESPONSE_HEADERS) {
    const value = response.headers.get(name);
    if (value !== null) headers.set(name, value);
  }
  return new Response(await response.arrayBuffer(), {
    status: response.status,
    statusText: response.statusText,
    headers,
  });
}

// `boxOrigin` is this worker's origin or another box of the workspace, which lets this origin
// read its client.
async function fetchFromBox(boxOrigin, path, init) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), BOX_FETCH_TIMEOUT_MS);
  try {
    const response = await fetch(new URL(path, boxOrigin), {
      ...init,
      redirect: 'error',
      signal: controller.signal,
    });
    if (!response.ok) throw new Error(`${path} is unavailable from ${boxOrigin}`);
    return await localResponse(response);
  } finally {
    clearTimeout(timer);
  }
}

function fetchShell(boxOrigin) {
  return fetchFromBox(boxOrigin, '/index.html', { cache: 'no-cache' });
}

// Trunk names a build file by its content's 64-bit hash in hexadecimal, which drops leading
// zeros; eight digits or more tell a hash from a word in another file's name.
function isContentHashedBuildAsset(pathname) {
  return /^\/[^/]+-[0-9a-f]{8,16}(?:_bg)?\.(?:css|js|wasm)$/.test(pathname);
}

// The page's request for a content-hashed build file and a shell update that needs it share one
// download into the shell cache: each download under way, by path, settles once it ends.
const buildAssetDownloads = new Map();

function shareBuildAssetDownload(pathname, download) {
  const ended = download.then(() => undefined, () => undefined);
  buildAssetDownloads.set(pathname, ended);
  ended.then(() => {
    if (buildAssetDownloads.get(pathname) === ended) buildAssetDownloads.delete(pathname);
  });
  return download;
}

function buildAssetDownloadEnded(pathname) {
  const download = buildAssetDownloads.get(pathname);
  if (download === undefined) return Promise.resolve();
  return new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`${pathname} is still downloading`)),
      BOX_FETCH_TIMEOUT_MS,
    );
    download.then(() => {
      clearTimeout(timer);
      resolve();
    });
  });
}

async function cacheBuildAsset(cache, boxOrigin, pathname) {
  await buildAssetDownloadEnded(pathname);
  if (await cache.match(pathname)) return;
  const stored = fetchFromBox(boxOrigin, pathname).then((response) => cache.put(pathname, response));
  await shareBuildAssetDownload(pathname, stored);
}

// Resolves once the shell cache holds every asset but the shell itself, fetching from `boxOrigin`
// those it lacks. A content-hashed build never changes, so one another cache holds is copied;
// `refreshUnhashedAssets` fetches the others again, which the server's ETags make a 304 when
// unchanged, and stores them only once all have arrived.
async function cacheShellAssets(boxOrigin, assets, refreshUnhashedAssets) {
  const cache = await caches.open(SHELL_CACHE);
  const unhashed = [];
  const hashed = [];
  for (const asset of assets) {
    if (asset === '/' || asset === '/index.html') continue;
    if (!isContentHashedBuildAsset(asset)) {
      if (refreshUnhashedAssets || !(await cache.match(asset))) unhashed.push(asset);
      continue;
    }
    if (await cache.match(asset)) continue;
    const previous = await caches.match(asset);
    if (previous) await cache.put(asset, previous);
    else hashed.push(asset);
  }
  const [responses] = await Promise.all([
    Promise.all(unhashed.map((asset) => fetchFromBox(boxOrigin, asset))),
    Promise.all(hashed.map((asset) => cacheBuildAsset(cache, boxOrigin, asset))),
  ]);
  await Promise.all(responses.map((response, index) => cache.put(unhashed[index], response)));
}

// Shell updates run one at a time, so one's cleanup cannot delete the files another is caching.
let shellUpdates = Promise.resolve();

function queueShellUpdate(update) {
  const queued = shellUpdates.then(update);
  shellUpdates = queued.catch(() => undefined);
  return queued;
}

// The offline fallback is the newest shell any box returned, and only its build assets stay
// cached. A shell replaces the held one once every asset it loads is cached, so an update cut
// short leaves the held shell able to start offline; resolves whether `response` became it.
function rememberShell(boxOrigin, response, { refreshUnhashedAssets = false } = {}) {
  return queueShellUpdate(async () => {
    if (await holdsNewerShellThan(response)) return false;
    const assets = shellAssets(await response.clone().text());
    await cacheShellAssets(boxOrigin, assets, refreshUnhashedAssets);
    const cache = await caches.open(SHELL_CACHE);
    await cache.put('/index.html', response.clone());
    await cache.put('/', response);
    const replacedBuildAssets = (await cache.keys()).filter((request) => {
      const { pathname } = new URL(request.url);
      return /^\/[^/]+\.(?:css|js|wasm)$/.test(pathname) && !assets.has(pathname);
    });
    await Promise.all(replacedBuildAssets.map((request) => cache.delete(request)));
    return true;
  });
}

// A held newer build stays, so the box's shell is then already superseded.
async function cacheNewestShell(boxOrigin) {
  const response = await fetchShell(boxOrigin);
  await rememberShell(boxOrigin, response, { refreshUnhashedAssets: true });
}

self.addEventListener('install', (event) => {
  event.waitUntil(cacheNewestShell(self.location.origin).then(() => self.skipWaiting()));
});

// A page asks before it reloads onto a box's newer client, so the reload starts that client even
// when its navigation falls back to the cache; the reply on the sent port says whether it did.
// The message names the box by its origin, and the bare type names this worker's own.
const CACHE_NEWEST_SHELL_MESSAGE = 'mimux.cache-newest-shell';

function requestedBoxOrigin(data) {
  if (data === CACHE_NEWEST_SHELL_MESSAGE) return self.location.origin;
  if (data?.type !== CACHE_NEWEST_SHELL_MESSAGE || typeof data.origin !== 'string') return null;
  try {
    const url = new URL(data.origin);
    return url.protocol === 'https:' || url.origin === self.location.origin ? url.origin : null;
  } catch {
    return null;
  }
}

self.addEventListener('message', (event) => {
  const [port] = event.ports;
  if (event.data === TAKE_SHELL_FALLBACKS_MESSAGE && port) {
    event.waitUntil(takeShellFallbacks().then((fallbacks) => port.postMessage(fallbacks)));
    return;
  }
  const boxOrigin = requestedBoxOrigin(event.data);
  if (!boxOrigin || !port) return;
  const cached = cacheNewestShell(boxOrigin).then(() => true, () => false);
  event.waitUntil(cached.then((reply) => port.postMessage(reply)));
});

async function activateShell() {
  const keys = await caches.keys();
  const staleShellCaches = keys.filter(
    (key) => key.startsWith('mimux-shell-') && key !== SHELL_CACHE,
  );
  const staleFileIconCaches = keys.filter(
    (key) => key.startsWith('mimux-file-icons-') && key !== FILE_ICON_CACHE,
  );
  await Promise.all(
    [...staleShellCaches, ...staleFileIconCaches].map((key) => caches.delete(key)),
  );
  await self.clients.claim();

  if (staleShellCaches.length === 0) return;
  const windowClients = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
  // Navigation waits for activation, so activation cannot wait for navigation.
  for (const client of windowClients) {
    client.navigate(client.url).catch(() => undefined);
  }
}

self.addEventListener('activate', (event) => {
  event.waitUntil(activateShell());
});

// Cache only static file extensions. Other GET requests stay network-first, so new API routes cannot become stale.
function isStaticAsset(pathname) {
  return /\.(?:css|js|wasm|png|svg|ico|woff2?|webmanifest)$/.test(pathname);
}

async function storeFromNetwork(cache, request) {
  const response = await fetch(request);
  if (response && response.status === 200 && response.type === 'basic') {
    await cache.put(request, response.clone()).catch(() => undefined);
  }
  return response;
}

async function cacheFirst(request, cacheName) {
  const cache = await caches.open(cacheName);
  const cached = await cache.match(request);
  if (cached) return cached;

  const { pathname } = new URL(request.url);
  const sharesDownload = cacheName === SHELL_CACHE && isContentHashedBuildAsset(pathname);
  if (!sharesDownload) return storeFromNetwork(cache, request);
  const underWay = buildAssetDownloads.get(pathname);
  if (underWay !== undefined) {
    await underWay;
    const downloaded = await cache.match(request);
    if (downloaded) return downloaded;
  }
  return shareBuildAssetDownload(pathname, storeFromNetwork(cache, request));
}

function respondWithCachedAsset(event, cacheName) {
  const response = cacheFirst(event.request, cacheName);
  event.respondWith(response);
  event.waitUntil(response.then(() => undefined, () => undefined));
}

function isShellResponse(response) {
  return response.ok && response.type === 'basic'
    && (response.headers.get('content-type') ?? '').startsWith('text/html');
}

// Reloads windows that started from the fallback once the server returns a different shell that
// is not older than the fallback.
async function reloadWhenShellChanges(fallbackHtml) {
  for (let attempt = 0; attempt < SHELL_RECOVERY_ATTEMPTS_MAX; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, SHELL_RECOVERY_INTERVAL_MS));
    const response = await fetchShell(self.location.origin).catch(() => null);
    if (!response) continue;
    const html = await response.clone().text();
    const remembered = await rememberShell(self.location.origin, response).catch(() => null);
    if (remembered === null) continue;
    if (!remembered || html === fallbackHtml) return;
    const windowClients = await self.clients.matchAll({ type: 'window' });
    await Promise.all(windowClients.map((client) => client.navigate(client.url)));
    return;
  }
}

// The page asks for the fallbacks the worker took since the last time it asked, and records them
// in its client event log; Cache Storage holds them, since the worker's own memory ends with it.
const TAKE_SHELL_FALLBACKS_MESSAGE = 'mimux.take-shell-fallbacks';
const SHELL_FALLBACKS_CACHE = 'mimux-client-events';
const SHELL_FALLBACKS_URL = '/__mimux/shell-fallbacks';
const SHELL_FALLBACKS_MAX = 32;

async function noteShellFallback(cause) {
  const cache = await caches.open(SHELL_FALLBACKS_CACHE);
  const held = await cache.match(SHELL_FALLBACKS_URL);
  const fallbacks = held ? await held.json().catch(() => []) : [];
  fallbacks.push({ at: Date.now(), cause });
  const kept = new Response(JSON.stringify(fallbacks.slice(-SHELL_FALLBACKS_MAX)), {
    headers: { 'content-type': 'application/json' },
  });
  await cache.put(SHELL_FALLBACKS_URL, kept);
}

async function takeShellFallbacks() {
  const cache = await caches.open(SHELL_FALLBACKS_CACHE);
  const held = await cache.match(SHELL_FALLBACKS_URL);
  if (!held) return [];
  await cache.delete(SHELL_FALLBACKS_URL);
  return held.json().catch(() => []);
}

// `cause` says why the page starts from the held shell: `timed_out`, `unreachable`, or `refused`.
async function shellFallback(cause) {
  const cached = await caches.match('/index.html');
  if (!cached) return null;
  const fallbackHtml = await cached.clone().text();
  const noted = noteShellFallback(cause).catch(() => undefined);
  return { response: cached, background: Promise.all([reloadWhenShellChanges(fallbackHtml), noted]) };
}

// Resolves to the navigation response and the cache work that must outlive it.
async function navigateWithOfflineFallback(request) {
  const controller = new AbortController();
  const network = fetch(request, { signal: controller.signal });
  // Handled at once so that a failure while the cache answers is not reported as unhandled.
  network.catch(() => undefined);
  // Without a held shell nothing could start in the server's place, so the launch waits for it.
  const fallbackHeld = (await caches.match('/index.html').catch(() => undefined)) !== undefined;
  const timer = fallbackHeld
    ? setTimeout(() => controller.abort(), NAVIGATION_TIMEOUT_MS)
    : undefined;
  let response;
  try {
    response = await network;
  } catch (error) {
    const fallback = await shellFallback(error?.name === 'AbortError' ? 'timed_out' : 'unreachable');
    if (fallback) return fallback;
    throw error;
  } finally {
    clearTimeout(timer);
  }
  if (isShellResponse(response)) {
    const held = await heldShell();
    if (held !== undefined && isOlderBuild(shellBuild(response), shellBuild(held))) {
      return { response: held, background: Promise.resolve() };
    }
    const background = rememberShell(self.location.origin, response.clone());
    return { response, background: background.catch(() => undefined) };
  }
  if (response.ok) return { response, background: Promise.resolve() };
  return (await shellFallback('refused')) || { response, background: Promise.resolve() };
}

self.addEventListener('fetch', (event) => {
  if (event.request.method !== 'GET') return;

  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin) return;

  // File previews and app frames are navigations, but an API failure must not render the app
  // inside the frame.
  if (url.pathname.startsWith('/api/')) {
    const isFrame =
      url.pathname.startsWith('/api/files/preview/') || url.pathname.startsWith('/api/apps/');
    if (isFrame && event.request.mode === 'navigate') {
      // Forwarded fetches lose their navigation destination; preserve it for preview controls.
      const headers = new Headers(event.request.headers);
      headers.set('x-mimux-preview-destination', event.request.destination);
      event.respondWith(fetch(event.request, { headers }));
      return;
    }
    // App event streams and media ranges go straight to the network, unbuffered and uncached.
    if (url.pathname.startsWith('/api/apps/')) return;
    event.respondWith(fetch(event.request));
    return;
  }

  if (event.request.mode === 'navigate') {
    const navigation = navigateWithOfflineFallback(event.request);
    event.respondWith(navigation.then((result) => result.response));
    event.waitUntil(navigation.then((result) => result.background, () => undefined));
    return;
  }

  if (url.pathname.startsWith(FILE_ICON_PATH_PREFIX)) {
    respondWithCachedAsset(event, FILE_ICON_CACHE);
    return;
  }

  if (isStaticAsset(url.pathname)) {
    respondWithCachedAsset(event, SHELL_CACHE);
    return;
  }

  event.respondWith(fetch(event.request).catch(() => caches.match(event.request)));
});

function declarativeNotification(event) {
  try {
    const payload = event.data ? event.data.json() : null;
    return payload && payload.notification ? payload.notification : null;
  } catch {
    return null;
  }
}

self.addEventListener('push', (event) => {
  const notification = declarativeNotification(event);
  if (!notification) return;
  event.waitUntil(
    self.registration.showNotification(notification.title, {
      body: notification.body,
      tag: notification.tag,
      data: { navigate: notification.navigate },
    }),
  );
});

async function openNotificationTarget(navigate) {
  const target = new URL(navigate || '/', self.location.origin);
  const windowClients = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
  for (const client of windowClients) {
    if (new URL(client.url).origin !== target.origin) continue;
    await client.focus();
    if ('navigate' in client) await client.navigate(target.href);
    return;
  }
  await self.clients.openWindow(target.href);
}

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const navigate = event.notification.data && event.notification.data.navigate;
  event.waitUntil(openNotificationTarget(navigate));
});
