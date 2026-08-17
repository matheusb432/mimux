const CACHE_VERSION = '2026-08-11-dom-renderer';
const SHELL_CACHE = `mimux-shell-${CACHE_VERSION}`;
const STATIC_SHELL = [
  '/',
  '/index.html',
  '/manifest.webmanifest',
  '/app-icon.svg',
  '/pwa-register.js',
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
  await Promise.all(keys.filter((key) => key !== SHELL_CACHE).map((key) => caches.delete(key)));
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

self.addEventListener('fetch', (event) => {
  if (event.request.method !== 'GET') return;
  if (event.request.url.includes('/ws')) return;

  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin) return;

  if (event.request.mode === 'navigate') {
    event.respondWith(fetch(event.request).catch(() => caches.match('/index.html')));
    return;
  }

  if (isStaticAsset(url.pathname)) {
    event.respondWith(
      caches.match(event.request).then((cached) => {
        if (cached) return cached;
        return fetch(event.request).then((response) => {
          if (!response || response.status !== 200 || response.type !== 'basic') return response;
          const copy = response.clone();
          caches.open(SHELL_CACHE).then((cache) => cache.put(event.request, copy));
          return response;
        });
      }),
    );
    return;
  }

  event.respondWith(fetch(event.request).catch(() => caches.match(event.request)));
});
