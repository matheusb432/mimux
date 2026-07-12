import { createServer, type Server } from 'node:http';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { extname, join } from 'node:path';

import { expect, test } from '@playwright/test';

import { clientDir, distDir, repoRoot } from './support/paths.js';
import { readWebManifest } from './support/manifest.js';
import { selectors } from './support/selectors.js';
import {
  builtAppSkipReason,
  startSappServe,
  type StartedSappServe
} from './support/sapp-serve.js';

const port = 7701;
const origin = `http://127.0.0.1:${port}`;
const mimeTypes = new Map([
  ['.css', 'text/css; charset=utf-8'],
  ['.html', 'text/html; charset=utf-8'],
  ['.js', 'text/javascript; charset=utf-8'],
  ['.json', 'application/json; charset=utf-8'],
  ['.png', 'image/png'],
  ['.svg', 'image/svg+xml; charset=utf-8'],
  ['.wasm', 'application/wasm'],
  ['.webmanifest', 'application/manifest+json; charset=utf-8']
]);

test('source declares the installable PWA contract', () => {
  const index = readText(clientDir, 'index.html');
  expect(index).toContain('rel="manifest"');
  expect(index).toContain('manifest.webmanifest');
  expect(index).toContain('apple-mobile-web-app-capable');
  expect(index).toContain('apple-touch-icon');
  expect(index).toContain('viewport-fit=cover');
  expect(index).toContain('pwa-register.js');

  // Styles are Tailwind v4 utilities now: design tokens, the reset, and the
  // body safe-area padding live in the global layer of styles/tailwind.css;
  // component insets (app bar top, tab/keybar/sheet bottom) are inline
  // utilities in the component `.rs` sources now. Scan the committed CSS
  // sources together so the inset contract still holds.
  const css = collectClientCss();
  for (const inset of [
    'safe-area-inset-top',
    'safe-area-inset-bottom',
    'safe-area-inset-left',
    'safe-area-inset-right'
  ]) {
    expect(css, `client styles must account for ${inset}`).toContain(inset);
  }

  const manifest = readWebManifest(join(clientDir, 'pwa', 'manifest.webmanifest'));
  expect(manifest.name).toBe('sapp phone agent');
  expect(manifest.shortName).toBe('sapp');
  expect(manifest.startUrl).toBe('/');
  expect(manifest.scope).toBe('/');
  expect(manifest.display).toBe('standalone');
  expect(manifest.displayOverride).toContain('fullscreen');
  expect(manifest.icons.some((icon) => icon.sizes === '180x180' && icon.src.includes('apple-touch-icon'))).toBe(true);
  expect(manifest.icons.some((icon) => icon.sizes === '192x192')).toBe(true);
  expect(manifest.icons.some((icon) => icon.sizes === '512x512')).toBe(true);

  for (const icon of manifest.icons) {
    const path = join(clientDir, 'pwa', icon.src.replace(/^\//, ''));
    expect(existsSync(path), `manifest icon missing: ${icon.src}`).toBe(true);
    expect(statSync(path).size, `manifest icon still looks like a stub: ${icon.src}`).toBeGreaterThan(2048);
  }

  const serviceWorker = readText(clientDir, 'pwa', 'sw.js');
  expect(serviceWorker).toContain("event.request.url.includes('/ws')");
  expect(serviceWorker).toContain("event.request.mode === 'navigate'");
  // Dynamic server data (e.g. /tab-profiles) must be network-first so no device
  // pins a stale copy — see tab-profiles-pwa-freshness.spec.ts. Guard the
  // static/dynamic split so a refactor can't silently reintroduce the old
  // cache-first-for-all model that broke cross-device profile sync.
  expect(serviceWorker).toContain('isStaticAsset');
  expect(serviceWorker).not.toContain("pathname === '/sessions'");
});

test('built service worker serves the offline shell', async ({ page, context }) => {
  test.skip(!existsSync(join(distDir, 'index.html')), 'crates/client/dist missing; run `just build-client` before pwa-static');
  test.skip(!existsSync(join(distDir, 'sw.js')), 'dist/sw.js missing; Trunk must copy the service worker');
  test.skip(
    !existsSync(join(distDir, 'manifest.webmanifest')),
    'dist/manifest.webmanifest missing; Trunk must copy the manifest'
  );

  const server = await listen(serveDist());
  try {
    await page.goto(origin, { waitUntil: 'networkidle' });
    await page.waitForFunction(async () => {
      if (navigator.serviceWorker?.controller !== null && navigator.serviceWorker?.controller !== undefined) {
        return true;
      }
      await navigator.serviceWorker?.ready;
      return true;
    });
    await page.waitForFunction(async () => {
      const keys = await caches.keys();
      return keys.some((key) => key.startsWith('sapp-shell-'));
    });

    await context.setOffline(true);
    await page.goto(origin, { waitUntil: 'domcontentloaded' });
    await expect(page.locator(selectors.appRoot)).toBeVisible();
    await expect(page.locator(selectors.manifestLink)).toHaveAttribute('href', '/manifest.webmanifest');
  } finally {
    await close(server);
  }
});

test('release server negotiates zstd and mounts the application', async ({ page }) => {
  const skipReason = builtAppSkipReason();
  test.skip(skipReason !== undefined, skipReason ?? '');
  const appPort = 7725;
  let server: StartedSappServe | undefined;
  try {
    server = await startSappServe({ port: appPort });
    const response = await page.goto(`http://127.0.0.1:${appPort}/`, {
      waitUntil: 'domcontentloaded'
    });
    if (response === null) throw new Error('initial navigation returned no HTTP response');
    const responseHeaders = await response.allHeaders();
    expect(responseHeaders['content-encoding']).toBe('zstd');
    expect(responseHeaders.vary).toContain('Accept-Encoding');
    await expect(page.locator(selectors.appRoot)).toBeVisible();
  } finally {
    server?.stop();
  }
});

function serveDist(): Server {
  return createServer((req, res) => {
    const url = new URL(req.url ?? '/', origin);
    const rel = url.pathname === '/' ? 'index.html' : url.pathname.slice(1);
    const path = join(distDir, rel);
    if (!path.startsWith(distDir) || !existsSync(path) || statSync(path).isDirectory()) {
      res.writeHead(404, { 'content-type': 'text/plain; charset=utf-8' });
      res.end('not found');
      return;
    }
    res.writeHead(200, { 'content-type': mimeTypes.get(extname(path)) ?? 'application/octet-stream' });
    res.end(readFileSync(path));
  });
}

async function listen(server: Server): Promise<Server> {
  await new Promise<void>((resolveListen) => {
    server.listen(port, '127.0.0.1', resolveListen);
  });
  return server;
}

async function close(server: Server): Promise<void> {
  await new Promise<void>((resolveClose, rejectClose) => {
    server.close((error) => {
      if (error === undefined) {
        resolveClose();
      } else {
        rejectClose(error);
      }
    });
  });
}

test('phone scroll: shell-body is a flex scroll container and screen clears the safe area', () => {
  const tailwind = readFileSync(join(repoRoot, 'crates/client/styles/tailwind.css'), 'utf8');
  // flexbug #1 fix: the shared scroll body must be allowed to shrink below
  // content. The `shell-body` `@utility` bundle was removed once its every
  // call site inlined the same run — assert the run survives inline in the
  // component sources instead of in tailwind.css.
  const clientSrc = collectClientSrc();
  expect(clientSrc, 'shell-body-equivalent inline utility run present').toMatch(
    /flex-1 overflow-auto min-h-0 flex flex-col/
  );
  // the last row must clear the fixed tabbar + home indicator.
  expect(tailwind).toMatch(/\.screen\s*\{[^}]*padding-bottom:\s*calc\(var\(--tabbar-h\)\s*\+\s*env\(safe-area-inset-bottom/s);
});

function readText(...parts: readonly string[]): string {
  return readFileSync(join(...parts), 'utf8');
}

/** Concatenate every committed CSS source under the client (the Tailwind
 *  global layer + `@utility` bundles) so cross-file style contracts can be
 *  asserted as a whole. */
function collectClientCss(): string {
  const chunks: string[] = [];
  const walk = (dir: string): void => {
    if (!existsSync(dir)) {
      return;
    }
    for (const name of readdirSync(dir)) {
      const full = join(dir, name);
      if (statSync(full).isDirectory()) {
        walk(full);
      } else if (name.endsWith('.css')) {
        chunks.push(readFileSync(full, 'utf8'));
      }
    }
  };
  walk(join(clientDir, 'styles'));
  walk(join(clientDir, 'src'));
  return chunks.join('\n');
}

/** Concatenate every committed Rust source under the client so an inline
 *  utility run (no longer factored into a tailwind.css `@utility` bundle)
 *  can be asserted against its call sites directly. */
function collectClientSrc(): string {
  const chunks: string[] = [];
  const walk = (dir: string): void => {
    if (!existsSync(dir)) {
      return;
    }
    for (const name of readdirSync(dir)) {
      const full = join(dir, name);
      if (statSync(full).isDirectory()) {
        walk(full);
      } else if (name.endsWith('.rs')) {
        chunks.push(readFileSync(full, 'utf8'));
      }
    }
  };
  walk(join(clientDir, 'src'));
  return chunks.join('\n');
}
