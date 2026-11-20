const CACHE_VERSION = '2026-11-03-local-apps';
const SHELL_CACHE = `mimux-shell-${CACHE_VERSION}`;
const FILE_ICON_CACHE_VERSION = 'catppuccin-1.26.0-material-5.38.1-catalog-1';
const FILE_ICON_CACHE = `mimux-file-icons-${FILE_ICON_CACHE_VERSION}`;
const FILE_ICON_PATH_PREFIX = '/file-icons/';
const STATIC_SHELL = [
  '/',
  '/index.html',
  '/manifest.webmanifest',
  '/app-icon.svg',
  '/pwa-register.js',
  '/preview-window.js',
  '/audio-session.js',
  '/xterm/xterm.css',
  '/xterm/xterm.js',
  '/xterm/addon-fit.js',
  '/icons/apple-touch-icon.png',
  '/icons/icon-192.png',
  '/icons/icon-512.png',
  '/fonts/maple-mono-regular.woff2',
  '/fonts/maple-mono-medium.woff2',
  '/fonts/maple-mono-bold.woff2',
  '/fonts/inter-latin.woff2',
];
// A reachable server returns the small shell well within this; past it the cached shell starts
// the app, which draws its saved workspace, and the shell check below reloads it if the server
// later returns a different one.
const NAVIGATION_TIMEOUT_MS = 1000;
const SHELL_RECOVERY_INTERVAL_MS = 1000;
const SHELL_RECOVERY_ATTEMPTS_MAX = 30;

function shellAssets(html) {
  const assets = new Set(STATIC_SHELL);
  for (const match of html.matchAll(/\b(?:href|src)=["'](\/[^"']+\.(?:css|js|wasm))["']/g)) {
    assets.add(match[1]);
  }
  return assets;
}

// The offline fallback is the newest shell the server returned, and only its build assets stay cached.
async function rememberShell(response) {
  const assets = shellAssets(await response.clone().text());
  const cache = await caches.open(SHELL_CACHE);
  await cache.put('/index.html', response.clone());
  await cache.put('/', response);
  const replacedBuildAssets = (await cache.keys()).filter((request) => {
    const { pathname } = new URL(request.url);
    return /^\/[^/]+\.(?:css|js|wasm)$/.test(pathname) && !assets.has(pathname);
  });
  await Promise.all(replacedBuildAssets.map((request) => cache.delete(request)));
  return [...assets];
}

async function fetchShell() {
  const response = await fetch('/index.html', { cache: 'no-cache' });
  if (!response.ok) throw new Error('The app shell is unavailable');
  return response;
}

function isContentHashedBuildAsset(pathname) {
  return /^\/[^/]+-[0-9a-f]{16}(?:_bg)?\.(?:css|js|wasm)$/.test(pathname);
}

// rememberShell already stored the shell, and a content-hashed build never changes, so only the
// rest is fetched; the server's ETags make an unchanged one a 304.
async function cacheShellAssets(assets) {
  const cache = await caches.open(SHELL_CACHE);
  const fetched = [];
  for (const asset of assets) {
    if (asset === '/' || asset === '/index.html') continue;
    if (!isContentHashedBuildAsset(asset)) {
      fetched.push(asset);
      continue;
    }
    if (await cache.match(asset)) continue;
    const previous = await caches.match(asset);
    if (previous) await cache.put(asset, previous);
    else fetched.push(asset);
  }
  await cache.addAll(fetched);
}

// Caching the build assets before the shell keeps the cached shell able to start offline.
async function cacheNewestShell() {
  const response = await fetchShell();
  await cacheShellAssets(shellAssets(await response.clone().text()));
  await rememberShell(response);
}

self.addEventListener('install', (event) => {
  event.waitUntil(cacheNewestShell().then(() => self.skipWaiting()));
});

// A page asks before it reloads onto a server's new client, so the reload starts that client even
// when its navigation falls back to the cache; the reply on the sent port says whether it did.
const CACHE_NEWEST_SHELL_MESSAGE = 'mimux.cache-newest-shell';

self.addEventListener('message', (event) => {
  const [port] = event.ports;
  if (event.data !== CACHE_NEWEST_SHELL_MESSAGE || !port) return;
  const cached = cacheNewestShell().then(() => true, () => false);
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

async function cacheFirst(request, cacheName) {
  const cache = await caches.open(cacheName);
  const cached = await cache.match(request);
  if (cached) return cached;

  const response = await fetch(request);
  if (response && response.status === 200 && response.type === 'basic') {
    await cache.put(request, response.clone()).catch(() => undefined);
  }
  return response;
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

// Reloads windows that started from the fallback once the server returns a different shell.
async function reloadWhenShellChanges(fallbackHtml) {
  for (let attempt = 0; attempt < SHELL_RECOVERY_ATTEMPTS_MAX; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, SHELL_RECOVERY_INTERVAL_MS));
    const response = await fetchShell().catch(() => null);
    if (!response) continue;
    const html = await response.clone().text();
    await rememberShell(response);
    if (html === fallbackHtml) return;
    const windowClients = await self.clients.matchAll({ type: 'window' });
    await Promise.all(windowClients.map((client) => client.navigate(client.url)));
    return;
  }
}

async function shellFallback() {
  const cached = await caches.match('/index.html');
  if (!cached) return null;
  const fallbackHtml = await cached.clone().text();
  return { response: cached, background: reloadWhenShellChanges(fallbackHtml) };
}

// Resolves to the navigation response and the cache work that must outlive it.
async function navigateWithOfflineFallback(request) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), NAVIGATION_TIMEOUT_MS);
  let response;
  try {
    response = await fetch(request, { signal: controller.signal });
  } catch (error) {
    const fallback = await shellFallback();
    if (fallback) return fallback;
    throw error;
  } finally {
    clearTimeout(timer);
  }
  if (isShellResponse(response)) {
    return { response, background: rememberShell(response.clone()).catch(() => undefined) };
  }
  if (response.ok) return { response, background: Promise.resolve() };
  return (await shellFallback()) || { response, background: Promise.resolve() };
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
