import { expect, test, type Page } from '@playwright/test';
import { builtAppSkipReason, startSappServe, type StartedSappServe } from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const port = 7714;
const url = `http://127.0.0.1:${port}`;
const skipReason = builtAppSkipReason();
test.skip(skipReason !== undefined, skipReason ?? '');

// The server streams a `{"type":"mode","attach":<bool>}` text frame over the
// PTY WebSocket before any output. An ad-hoc "+ new shell" always resolves to
// a plain $HOME shell (attach:false), so waiting for that frame (rather than
// racing it) is what makes the close button deterministically show the
// confirm dialog instead of the instant-close path (mirrors
// terminal-attach-close.spec.ts's trackModeFrames).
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

test('new shell opens in HOME, and closing the active tab via confirm Close returns to the picker with no crash', async ({ page }) => {
  let server: StartedSappServe | undefined;
  const consoleErrors: string[] = [];
  let wsReady = false;
  try {
    server = await startSappServe({ port });
    page.on('console', (m) => {
      if (m.type() === 'error') consoleErrors.push(m.text());
    });
    const modes = trackModeFrames(page);
    page.on('websocket', (ws) => ws.on('framesent', (frame) => {
      if (typeof frame.payload === 'string' && frame.payload.includes('"type":"resize"')) wsReady = true;
    }));

    // No `?term=` — the app's default/boot route is the terminal picker.
    await page.goto(url, { waitUntil: 'domcontentloaded' });
    await expect(page.locator(selectors.terminalPickerEyebrow).filter({ hasText: 'tabs' })).toBeVisible();

    // "+ new shell" opens a fresh ad-hoc shell with cwd: None, which the
    // server resolves to a plain shell in $HOME.
    await page.getByRole('button', { name: '+ new shell' }).click();
    await expect(page.locator(selectors.termHost)).toBeVisible();
    await expect.poll(() => wsReady, { timeout: 8_000 }).toBe(true);
    expect(consoleErrors).toEqual([]);

    // Wait for the real mode verdict before touching the close control —
    // an ad-hoc shell always answers attach:false.
    await expect.poll(() => modes.received.includes(false), { timeout: 10_000 }).toBe(true);
    expect(modes.received.includes(true)).toBe(false);

    const closeButton = page.getByRole('button', { name: 'Close terminal tab' });
    await expect(closeButton).toBeVisible();
    await closeButton.click();

    // Confirm the close (the reentrant-dispose crash path Task 7 fixed) —
    // not Cancel.
    const dialog = page.getByRole('dialog');
    await expect(dialog).toBeVisible();
    await dialog.getByRole('button', { name: 'Close', exact: true }).click();

    await expect(dialog).toHaveCount(0);
    await expect(page.locator(selectors.terminalPickerEyebrow).filter({ hasText: 'tabs' })).toBeVisible();
    await expect(page.getByText('no tabs yet — open a new shell below')).toBeVisible();
    expect(consoleErrors).toEqual([]);
  } finally {
    server?.stop();
  }
});
