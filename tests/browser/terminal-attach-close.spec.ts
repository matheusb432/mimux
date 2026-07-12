import { expect, test, type Page } from '@playwright/test';
import {
  builtAppSkipReason,
  fakeZellijFixture,
  startSappServe,
  type StartedSappServe
} from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const skipReason = builtAppSkipReason();
test.skip(skipReason !== undefined, skipReason ?? '');

// The server streams a `{"type":"mode","attach":<bool>}` text frame over the
// PTY WebSocket before any output, telling the client whether closing the tab
// detaches (a live-session reattach) or kills a plain shell. Capturing those
// frames lets a test wait for the *real* attach verdict before touching the
// close control, instead of racing the async frame or trusting the None
// default (which happens to share the instant-close branch).
function trackModeFrames(page: Page): { readonly received: boolean[] } {
  const received: boolean[] = [];
  page.on('websocket', (ws) => {
    ws.on('framereceived', (frame) => {
      const payload = frame.payload;
      if (typeof payload !== 'string') return;
      const match = /"type":"mode","attach":(true|false)/.exec(payload);
      if (match !== null) received.push(match[1] === 'true');
    });
  });
  return { received };
}

test('an attached live-session tab closes instantly with no confirm dialog', async ({ page }) => {
  const port = 7712;
  let server: StartedSappServe | undefined;
  try {
    // `attachy` is live per the fake zellij, so opening it (no cwd) resolves to
    // an AttachSession — the instant-close path, since closing only detaches.
    const zellij = fakeZellijFixture(['attachy']);
    server = await startSappServe({ port, zellij });
    const modes = trackModeFrames(page);

    await page.goto(`http://127.0.0.1:${port}/?term=attachy`, { waitUntil: 'domcontentloaded' });
    await expect(page.locator(selectors.termHost)).toBeVisible();

    await expect.poll(() => modes.received.includes(true), { timeout: 10_000 }).toBe(true);
    expect(modes.received.includes(false)).toBe(false);

    const closeButton = page
      .locator(`${selectors.terminalTabItem}[data-tab-name="attachy"]`)
      .getByRole('button', { name: 'Close terminal tab' });
    await expect(closeButton).toBeVisible();
    await closeButton.click();

    // Instant close: no "Close shell?" dialog, and — as the only open tab — the
    // close navigates straight to the picker.
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await expect(
      page.locator(selectors.terminalPickerEyebrow).filter({ hasText: 'tabs' })
    ).toBeVisible();
  } finally {
    server?.stop();
  }
});

test('a plain-shell tab confirms before closing', async ({ page }) => {
  const port = 7713;
  let server: StartedSappServe | undefined;
  try {
    // `plainsh` is NOT in the live set, so it resolves to a plain shell
    // (attach:false) — closing kills the process, so it must confirm first.
    const zellij = fakeZellijFixture(['attachy']);
    server = await startSappServe({ port, zellij });
    const modes = trackModeFrames(page);

    await page.goto(`http://127.0.0.1:${port}/?term=plainsh`, { waitUntil: 'domcontentloaded' });
    await expect(page.locator(selectors.termHost)).toBeVisible();

    await expect.poll(() => modes.received.includes(false), { timeout: 10_000 }).toBe(true);
    expect(modes.received.includes(true)).toBe(false);

    const closeButton = page
      .locator(`${selectors.terminalTabItem}[data-tab-name="plainsh"]`)
      .getByRole('button', { name: 'Close terminal tab' });
    await expect(closeButton).toBeVisible();
    await closeButton.click();

    // The confirm gate opens and the tab stays open until it is confirmed.
    const dialog = page.getByRole('dialog');
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText('Close shell?')).toBeVisible();
    await expect(closeButton).toBeVisible();

    await dialog.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await expect(
      page.locator(selectors.terminalPickerEyebrow).filter({ hasText: 'tabs' })
    ).toBeVisible();
  } finally {
    server?.stop();
  }
});
