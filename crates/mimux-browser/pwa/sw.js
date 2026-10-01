const CACHE_VERSION = '2026-09-27-preview-navigation';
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
  '/xterm/xterm.css',
  '/xterm/xterm.js',
  '/xterm/addon-fit.js',
  '/icons/apple-touch-icon.png',
  '/icons/icon-192.png',
  '/icons/icon-512.png',
  '/fonts/maple-mono-regular.woff2',
  '/fonts/maple-mono-medium.woff2',
  '/fonts/maple-mono-bold.woff2',
];

async function shellAssetsFromIndex() {
  const response = await fetch('/index.html', { cache: 'no-cache' });
  if (!response.ok) throw new Error('The app shell is unavailable');
  const html = await response.clone().text();
  const assets = new Set(STATIC_SHELL);
  assets.add('/');

  for (const match of html.matchAll(/\b(?:href|src)=["'](\/[^"']+\.(?:css|js|wasm))["']/g)) {
    assets.add(match[1]);
  }

  const cache = await caches.open(SHELL_CACHE);
  await cache.put('/index.html', response.clone());
  await cache.put('/', response);
  return [...assets];
}

self.addEventListener('install', (event) => {
  event.waitUntil(
    shellAssetsFromIndex()
      .then((assets) => caches.open(SHELL_CACHE).then((cache) => cache.addAll(assets)))
      .then(() => self.skipWaiting()),
  );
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
  await Promise.all(windowClients.map((client) => client.navigate(client.url)));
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

async function navigateWithOfflineFallback(request) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 3000);
  try {
    const response = await fetch(request, { signal: controller.signal });
    if (response.ok) return response;
    const cached = await caches.match('/index.html');
    return cached || response;
  } catch (error) {
    const cached = await caches.match('/index.html');
    if (cached) return cached;
    throw error;
  } finally {
    clearTimeout(timer);
  }
}

self.addEventListener('fetch', (event) => {
  if (event.request.method !== 'GET') return;

  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin) return;

  // File previews are navigations, but an API failure must not render the app inside the frame.
  if (url.pathname.startsWith('/api/')) {
    if (url.pathname.startsWith('/api/files/preview/') && event.request.mode === 'navigate') {
      // Forwarded fetches lose their navigation destination; preserve it for preview controls.
      const headers = new Headers(event.request.headers);
      headers.set('x-mimux-preview-destination', event.request.destination);
      event.respondWith(fetch(event.request, { headers }));
      return;
    }
    event.respondWith(fetch(event.request));
    return;
  }

  if (event.request.mode === 'navigate') {
    event.respondWith(navigateWithOfflineFallback(event.request));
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
