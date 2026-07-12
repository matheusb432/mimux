import { expect, test, type Page } from '@playwright/test';
import { builtAppSkipReason, startSappServe, type StartedSappServe } from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

// SSH-0059: iOS can silently drop the PTY WebSocket while this PWA is
// backgrounded (most aggressively under Low Power Mode) without the page
// ever observing a `close` event — the JS/wasm event loop itself is
// suspended until the tab is foregrounded again, and `readyState` stays
// frozen at OPEN even though the connection is dead. So resume must force a
// reconnect unconditionally, not gate it on `readyState != OPEN`. Headless
// Chromium/WebKit have no real "background the tab" primitive, so this
// reproduces the OS behavior the same way terminal-touch.spec.ts reproduces
// multi-touch: by synthesizing the DOM signals the app actually listens to
// (here, `document.hidden`/`visibilitychange`).

declare global {
  interface Window {
    __wsInstances: WebSocket[];
    __dispatchSocketClose: (index: number) => void;
    __setHidden: (hidden: boolean) => void;
  }
}

const WS_OPEN = 1;
const WS_CLOSED = 3;

const port = 7702;
const url = `http://127.0.0.1:${port}/?term=__sapp_echo__`;
const skipReason = builtAppSkipReason();
test.skip(skipReason !== undefined, skipReason ?? '');

function hasSentByte(frames: readonly Buffer[], byte: number): boolean {
  return frames.some((frame) => frame.includes(byte));
}

async function installTerminalReconnectHarness(page: Page): Promise<void> {
  // Track every WebSocket the page opens (init + reconnect) and let the test
  // flip `document.hidden`/dispatch `visibilitychange` on demand — both are
  // otherwise unreachable from outside a real OS background event.
  await page.addInitScript(() => {
    window.__wsInstances = [];
    const NativeWebSocket = window.WebSocket;
    window.WebSocket = new Proxy(NativeWebSocket, {
      construct(target, args: ConstructorParameters<typeof WebSocket>) {
        const socket = new target(...args);
        window.__wsInstances.push(socket);
        return socket;
      }
    });
    window.__dispatchSocketClose = (index: number) => {
      const socket = window.__wsInstances[index];
      if (socket === undefined) {
        throw new Error(`missing WebSocket at index ${index}`);
      }
      socket.dispatchEvent(new CloseEvent('close', { code: 1000, reason: 'stale test close' }));
    };
    let hidden = false;
    Object.defineProperty(document, 'hidden', { get: () => hidden, configurable: true });
    Object.defineProperty(document, 'visibilityState', {
      get: () => (hidden ? 'hidden' : 'visible'),
      configurable: true
    });
    window.__setHidden = (next: boolean) => {
      hidden = next;
      document.dispatchEvent(new Event('visibilitychange'));
    };
  });
}

test('terminal reconnects and input recovers on resume even though the backgrounded socket still reports OPEN', async ({
  page
}) => {
  let server: StartedSappServe | undefined;
  const sent: Buffer[] = [];
  let resizeFrames = 0;

  try {
    server = await startSappServe({ port });

    await installTerminalReconnectHarness(page);

    page.on('console', (m) => {
      if (m.type() === 'error') console.log(`[browser console error] ${m.text()}`);
    });
    page.on('websocket', (ws) => {
      ws.on('framesent', (frame) => {
        const payload = frame.payload;
        if (typeof payload === 'string' && payload.includes('"type":"resize"')) resizeFrames += 1;
        if (typeof payload !== 'string') sent.push(Buffer.from(payload));
      });
    });

    await page.goto(url, { waitUntil: 'domcontentloaded' });
    await expect.poll(() => resizeFrames, { timeout: 8_000 }).toBeGreaterThan(0);
    await expect(page.locator(selectors.xtermHelperTextarea)).toBeAttached();

    await expect(page.evaluate(() => window.__wsInstances.length)).resolves.toBe(1);

    // Background the tab without ever closing the socket — this is the iOS
    // suspend case: the event loop freezes, no `close` event fires, and
    // `readyState` stays exactly where it was (OPEN).
    await page.evaluate(() => window.__setHidden(true));
    await expect(page.evaluate(() => window.__wsInstances[0]?.readyState)).resolves.toBe(WS_OPEN);

    // Still backgrounded: no reconnect attempt yet (mirrors "renders normally,
    // but frozen" — nothing recovers until the tab is foregrounded).
    await expect(page.evaluate(() => window.__wsInstances.length)).resolves.toBe(1);

    // Foreground the tab — resume must force a new connection unconditionally,
    // not gate on `readyState`, since the still-OPEN socket is the whole bug.
    const resizeFramesBeforeResume = resizeFrames;
    await page.evaluate(() => window.__setHidden(false));

    await expect
      .poll(() => page.evaluate(() => window.__wsInstances.length), { timeout: 5_000 })
      .toBe(2);
    await expect
      .poll(() => resizeFrames, { timeout: 5_000 })
      .toBeGreaterThan(resizeFramesBeforeResume);

    // Input must actually reach the (hermetic echo) PTY again over the new
    // socket — this is the freeze the bug report describes.
    const sentOffset = sent.length;
    const focused = await page.evaluate((textareaSel) => {
      const textarea = document.querySelector(textareaSel);
      if (!(textarea instanceof HTMLElement)) return false;
      textarea.focus();
      return document.activeElement === textarea;
    }, selectors.xtermHelperTextarea);
    expect(focused, 'xterm helper textarea could not be focused after reconnect').toBe(true);

    await page.keyboard.type('q');
    await expect.poll(() => hasSentByte(sent.slice(sentOffset), 0x71), { timeout: 4_000 }).toBe(true);
  } finally {
    server?.stop();
  }
});

test('obsolete socket close after resume does not attach another terminal socket', async ({ page }) => {
  let server: StartedSappServe | undefined;
  let resizeFrames = 0;

  try {
    server = await startSappServe({ port });
    await installTerminalReconnectHarness(page);

    page.on('console', (m) => {
      if (m.type() === 'error') console.log(`[browser console error] ${m.text()}`);
    });
    page.on('websocket', (ws) => {
      ws.on('framesent', (frame) => {
        const payload = frame.payload;
        if (typeof payload === 'string' && payload.includes('"type":"resize"')) resizeFrames += 1;
      });
    });

    await page.goto(url, { waitUntil: 'domcontentloaded' });
    await expect.poll(() => resizeFrames, { timeout: 8_000 }).toBeGreaterThan(0);
    await expect(page.locator(selectors.xtermHelperTextarea)).toBeAttached();
    await expect(page.evaluate(() => window.__wsInstances.length)).resolves.toBe(1);

    await page.evaluate(() => window.__setHidden(true));
    await page.evaluate(() => window.__wsInstances[0]?.close());
    await expect
      .poll(() => page.evaluate(() => window.__wsInstances[0]?.readyState))
      .toBe(WS_CLOSED);

    const resizeFramesBeforeResume = resizeFrames;
    await page.evaluate(() => window.__setHidden(false));
    await expect
      .poll(() => page.evaluate(() => window.__wsInstances.length), { timeout: 5_000 })
      .toBe(2);
    await expect
      .poll(() => resizeFrames, { timeout: 5_000 })
      .toBeGreaterThan(resizeFramesBeforeResume);

    await page.evaluate(() => window.__dispatchSocketClose(0));

    await expect(page.evaluate(() => window.__wsInstances.length)).resolves.toBe(2);
    await expect(page.evaluate(() => window.__wsInstances[1]?.readyState)).resolves.toBe(WebSocket.OPEN);
  } finally {
    server?.stop();
  }
});
