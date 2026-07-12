import { expect, test, type Page } from '@playwright/test';
import {
  activeTabProfileFixture,
  builtAppSkipReason,
  fakeZellijFixture,
  startSappServe,
  type StartedSappServe
} from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const skipReason = builtAppSkipReason();
test.skip(skipReason !== undefined, skipReason ?? '');

declare global {
  interface Window {
    __stressSockets: WebSocket[];
  }
}

const transitions = 100;

async function swipeToNextSession(page: Page): Promise<void> {
  await page.evaluate((appbarSelector) => {
    const appbar = document.querySelector(appbarSelector);
    if (!(appbar instanceof HTMLElement)) {
      throw new Error(`missing terminal app bar: ${appbarSelector}`);
    }
    const rect = appbar.getBoundingClientRect();
    const startX = rect.right - 20;
    const endX = rect.left + 20;
    const y = rect.top + rect.height / 2;
    const touch = (identifier: number, clientX: number) =>
      new Touch({ identifier, target: appbar, clientX, clientY: y });
    const start = touch(1, startX);
    const end = touch(1, endX);
    appbar.dispatchEvent(new TouchEvent('touchstart', {
      bubbles: true,
      cancelable: true,
      touches: [start],
      targetTouches: [start],
      changedTouches: [start]
    }));
    appbar.dispatchEvent(new TouchEvent('touchend', {
      bubbles: true,
      cancelable: true,
      touches: [],
      targetTouches: [],
      changedTouches: [end]
    }));
  }, selectors.appbar);
}

test('rapid switching settles to one interactive terminal socket', async ({ page }) => {
  const names = Array.from({ length: 8 }, (_, i) => `stress-${i}`);
  const consoleErrors: string[] = [];
  page.on('console', (message) => {
    if (message.type() === 'error') consoleErrors.push(message.text());
  });
  await page.addInitScript(() => {
    const native = window.WebSocket;
    window.__stressSockets = [];
    window.WebSocket = new Proxy(native, {
      construct(target, args: ConstructorParameters<typeof WebSocket>) {
        const socket = new target(...args);
        window.__stressSockets.push(socket);
        return socket;
      }
    });
  });

  const port = 7724;
  let server: StartedSappServe | undefined;
  try {
    server = await startSappServe({
      port,
      zellij: fakeZellijFixture(names),
      xdgConfigHome: activeTabProfileFixture('stress', names)
    });
    await page.goto(`http://127.0.0.1:${port}/?term=${names[0]}`);
    await expect(page.locator(selectors.termHost)).toBeVisible();

    for (let i = 1; i <= transitions; i += 1) {
      const name = names[i % names.length];
      if (name === undefined) {
        throw new Error(`missing stress session for transition ${i}`);
      }
      if (i % 10 === 0) {
        await swipeToNextSession(page);
      } else {
        await page.locator(`[data-terminal-tab][data-tab-name="${name}"] button`).first().click();
      }
      await expect(page.locator(selectors.appTitle)).toHaveText(name);
    }

    await expect.poll(() => page.evaluate(() => {
      const states = window.__stressSockets.map((socket) => socket.readyState);
      return {
        total: states.length,
        connecting: states.filter((state) => state === WebSocket.CONNECTING).length,
        open: states.filter((state) => state === WebSocket.OPEN).length,
        obsolete: states.slice(0, -1).every((state) =>
          state === WebSocket.CLOSING || state === WebSocket.CLOSED
        )
      };
    }), { timeout: 15_000 }).toEqual({
      total: transitions + 1,
      connecting: 0,
      open: 1,
      obsolete: true
    });
    await expect(page.locator(selectors.xtermHelperTextarea)).toBeAttached();
    await page.locator(selectors.xtermHelperTextarea).focus();
    await page.keyboard.type('stable');
    await expect(page.locator(selectors.xtermRows)).toContainText('stable');
    expect(consoleErrors).toEqual([]);
  } finally {
    server?.stop();
  }
});
