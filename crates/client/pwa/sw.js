const CACHE_VERSION = '2026-07-03';
const SHELL_CACHE = `sapp-shell-${CACHE_VERSION}`;
const STATIC_SHELL = [
  '/',
  '/index.html',
  '/manifest.webmanifest',
  '/pwa-register.js',
  '/xterm/xterm.css',
  '/xterm/xterm.js',
  '/xterm/addon-fit.js',
  '/icons/apple-touch-icon.png',
  '/icons/icon-192.png',
  '/icons/icon-512.png',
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

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(keys.filter((key) => key !== SHELL_CACHE).map((key) => caches.delete(key))),
      )
      .then(() => self.clients.claim()),
  );
});

// Static shell assets (hashed .js/.wasm/.css, icons, fonts, the manifest) are
// immutable and safe to serve from cache; every other GET is dynamic server
// data (/tab-profiles, /fs/*, /sessions, /zellij, …) that MUST hit the
// network so every device reflects current server state. Default-to-network is
// deliberate: a new API route stays fresh without being added to any allow-list.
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

  // Dynamic data: network-first, falling back to any cached copy only when
  // offline (best-effort — the app needs the server to be useful anyway).
  event.respondWith(fetch(event.request).catch(() => caches.match(event.request)));
});
