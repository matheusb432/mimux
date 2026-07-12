import { expect, test } from '@playwright/test';
import { builtAppSkipReason, startSappServe, type StartedSappServe } from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const port = 7698;
const url = `http://127.0.0.1:${port}/?term=__sapp_echo__`;
const skipReason = builtAppSkipReason();
test.skip(skipReason !== undefined, skipReason ?? '');

function hasSentSeq(frames: readonly Buffer[], seq: string): boolean {
  const needle = Buffer.from(seq, 'latin1');
  return frames.some((f) => f.includes(needle));
}

test('terminal touch: two-finger swipe, tap, and roller send no SGR mouse reports on a plain shell', async ({ page }) => {
  let server: StartedSappServe | undefined;
  const sent: Buffer[] = [];
  let wsReady = false;
  try {
    server = await startSappServe({ port });
    page.on('console', (m) => { if (m.type() === 'error') console.log(`[browser console error] ${m.text()}`); });
    page.on('websocket', (ws) => ws.on('framesent', (frame) => {
      const p = frame.payload;
      if (typeof p === 'string' && p.includes('"type":"resize"')) wsReady = true;
      if (typeof p !== 'string') sent.push(Buffer.from(p));
    }));

    await page.goto(url, { waitUntil: 'domcontentloaded' });
    await expect(page.locator(selectors.termHost)).toBeVisible();
    await expect.poll(() => wsReady, { timeout: 8_000 }).toBe(true);

    // Two-finger upward swipe on the host → SSH-0058 dropped the touch-driven
    // scroll gesture (the analog roller is now the only way to move
    // scrollback), so this must send no wheel frames at all.
    await page.evaluate((hostSel) => {
      const host = document.querySelector(hostSel)!;
      const r = host.getBoundingClientRect();
      const mk = (cy: number) => [
        new Touch({ identifier: 1, target: host, clientX: r.left + 40, clientY: cy }),
        new Touch({ identifier: 2, target: host, clientX: r.left + 80, clientY: cy }),
      ];
      const fire = (type: string, cy: number) => host.dispatchEvent(new TouchEvent(type, {
        bubbles: true, cancelable: true, touches: type === 'touchend' ? [] : mk(cy),
        targetTouches: type === 'touchend' ? [] : mk(cy), changedTouches: mk(cy),
      }));
      const startY = r.top + r.height * 0.8;
      fire('touchstart', startY);
      for (let i = 1; i <= 6; i++) fire('touchmove', startY - i * 20);
      fire('touchend', startY - 120);
    }, selectors.termHost);
    expect(hasSentSeq(sent, '\x1b[<65;')).toBe(false);
    expect(hasSentSeq(sent, '\x1b[<64;')).toBe(false);

    // Single-finger tap → on a plain shell (mouse tracking never enabled),
    // this only refocuses the terminal; it must not leak an SGR mouse report.
    await page.evaluate((hostSel) => {
      const host = document.querySelector(hostSel)!;
      const r = host.getBoundingClientRect();
      const t = [new Touch({ identifier: 3, target: host, clientX: r.left + 30, clientY: r.top + 20 })];
      host.dispatchEvent(new TouchEvent('touchstart', { bubbles: true, cancelable: true, touches: t, targetTouches: t, changedTouches: t }));
      host.dispatchEvent(new TouchEvent('touchend', { bubbles: true, cancelable: true, touches: [], targetTouches: [], changedTouches: t }));
    }, selectors.termHost);
    await page.waitForTimeout(400);
    expect(hasSentSeq(sent, '\x1b[<0;')).toBe(false);

    // Analog roller: drag the knob down → on a plain shell this routes to
    // xterm's local `scrollLines` (no WS frame at all), not an SGR wheel report.
    const rollerSentOffset = sent.length;
    await page.evaluate((rollerSel) => {
      const knob = document.querySelector(rollerSel)!;
      const r = knob.getBoundingClientRect();
      const cx = r.left + r.width / 2;
      const at = (cy: number) => [new Touch({ identifier: 9, target: knob, clientX: cx, clientY: cy })];
      const fire = (type: string, cy: number, t: Touch[]) => knob.dispatchEvent(new TouchEvent(type, {
        bubbles: true, cancelable: true, touches: type === 'touchend' ? [] : t,
        targetTouches: type === 'touchend' ? [] : t, changedTouches: t,
      }));
      const start = r.top + r.height / 2;
      fire('touchstart', start, at(start));
      fire('touchmove', start + 60, at(start + 60));
    }, selectors.scrollRollerKnob);
    await page.waitForTimeout(400);
    expect(hasSentSeq(sent.slice(rollerSentOffset), '\x1b[<65;')).toBe(false);
    await page.evaluate((rollerSel) => {
      const knob = document.querySelector(rollerSel)!;
      knob.dispatchEvent(new TouchEvent('touchend', { bubbles: true, cancelable: true, touches: [], targetTouches: [], changedTouches: [] }));
    }, selectors.scrollRollerKnob);
  } finally {
    server?.stop();
  }
});

test('plain-shell tab close asks for confirmation; cancel leaves the tab open', async ({ page }) => {
  let server: StartedSappServe | undefined;
  let wsReady = false;
  const closePort = port + 1;
  try {
    server = await startSappServe({ port: closePort });
    page.on('websocket', (ws) => ws.on('framesent', (frame) => {
      if (typeof frame.payload === 'string' && frame.payload.includes('"type":"resize"')) wsReady = true;
    }));

    // __sapp_echo__ is a plain (non-attach) shell — Task 6's mode frame says
    // attach:false, so the close button on its (active) tab must confirm.
    await page.goto(`http://127.0.0.1:${closePort}/?term=__sapp_echo__`, { waitUntil: 'domcontentloaded' });
    await expect(page.locator(selectors.termHost)).toBeVisible();
    await expect.poll(() => wsReady, { timeout: 8_000 }).toBe(true);

    const closeButton = page.getByRole('button', { name: 'Close terminal tab' });
    await expect(closeButton).toBeVisible();
    await closeButton.click();

    const dialog = page.getByRole('dialog');
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText('Closing this tab ends the shell');

    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog).toHaveCount(0);
    await expect(page.locator(selectors.terminalTabItem)).toHaveCount(1);
  } finally {
    server?.stop();
  }
});
