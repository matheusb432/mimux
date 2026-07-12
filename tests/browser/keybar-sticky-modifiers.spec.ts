import { expect, test, type Page } from '@playwright/test';

import { builtAppSkipReason, startSappServe, type StartedSappServe } from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

// Phone regression repro (touch, not mouse): sticky modifiers must survive
// REPEATED use. Reported: Ctrl armed/applied once then broke on subsequent
// taps; Alt never applied at all.
test.use({ hasTouch: true });

const port = 7701;
const url = `http://127.0.0.1:${port}/?term=__sapp_echo__`;
const skipReason = builtAppSkipReason();

test.skip(skipReason !== undefined, skipReason ?? '');

const armedSelector = (label: string): string =>
  `${selectors.keybarKey}.armed:has-text("${label}")`;

test('sticky Ctrl and Alt arm, apply, and re-arm across repeated touch taps', async ({ page }) => {
  let server: StartedSappServe | undefined;
  const sent: Buffer[] = [];
  let wsReady = false;

  try {
    server = await startSappServe({ port });

    page.on('console', (message) => {
      if (message.type() === 'error') {
        console.log(`[browser console error] ${message.text()}`);
      }
    });
    page.on('websocket', (ws) => {
      ws.on('framesent', (frame) => {
        const payload = frame.payload;
        if (typeof payload === 'string' && payload.includes('"type":"resize"')) {
          wsReady = true;
        }
        if (typeof payload !== 'string') {
          sent.push(Buffer.from(payload));
        }
      });
    });

    await page.goto(url, { waitUntil: 'domcontentloaded' });
    await expect(page.locator(selectors.keybar)).toBeAttached();
    await expect.poll(() => wsReady, { timeout: 8_000 }).toBe(true);

    // Simulate the soft keyboard being open (headless has no IME): the keybar
    // only becomes visible/tappable under `data-keyboard="open"`.
    await page.evaluate(() => {
      document.documentElement.style.setProperty('--kb', '320px');
      document.documentElement.dataset['keyboard'] = 'open';
    });
    await expect(page.locator(selectors.keybar)).toBeVisible();

    await focusXterm(page);

    const ctrl = page.locator(`${selectors.keybarKey}:has-text("Ctrl")`);
    const alt = page.locator(`${selectors.keybarKey}:has-text("Alt")`);

    // Round 1: Ctrl arms, keeps xterm focused, and rewrites the next key.
    await ctrl.tap();
    await assertXtermFocused(page, 'Ctrl tap #1');
    await expect(page.locator(armedSelector('Ctrl'))).toBeVisible();
    await page.keyboard.type('l');
    await expect.poll(() => hasSentSeq(sent, '\x0c'), { timeout: 3_000 }).toBe(true);
    await expect(page.locator(armedSelector('Ctrl'))).toHaveCount(0);

    // Round 2 (regression): a SECOND Ctrl tap must arm again.
    await ctrl.tap();
    await assertXtermFocused(page, 'Ctrl tap #2');
    await expect(page.locator(armedSelector('Ctrl'))).toBeVisible();
    await page.keyboard.type('a');
    await expect.poll(() => hasSentSeq(sent, '\x01'), { timeout: 3_000 }).toBe(true);

    // Alt (regression): arms and ESC-prefixes the next key.
    await alt.tap();
    await assertXtermFocused(page, 'Alt tap');
    await expect(page.locator(armedSelector('Alt'))).toBeVisible();
    await page.keyboard.type('x');
    await expect.poll(() => hasSentSeq(sent, '\x1bx'), { timeout: 3_000 }).toBe(true);
  } finally {
    server?.stop();
  }
});

test('sticky modifiers survive Android-IME keystrokes (keydown 229 + textarea diff)', async ({ page }) => {
  let server: StartedSappServe | undefined;
  const sent: Buffer[] = [];
  let wsReady = false;

  try {
    server = await startSappServe({ port: port + 1 });

    page.on('websocket', (ws) => {
      ws.on('framesent', (frame) => {
        const payload = frame.payload;
        if (typeof payload === 'string' && payload.includes('"type":"resize"')) {
          wsReady = true;
        }
        if (typeof payload !== 'string') {
          sent.push(Buffer.from(payload));
        }
      });
    });

    await page.goto(`http://127.0.0.1:${port + 1}/?term=__sapp_echo__`, {
      waitUntil: 'domcontentloaded'
    });
    await expect(page.locator(selectors.keybar)).toBeAttached();
    await expect.poll(() => wsReady, { timeout: 8_000 }).toBe(true);
    await page.evaluate(() => {
      document.documentElement.style.setProperty('--kb', '320px');
      document.documentElement.dataset['keyboard'] = 'open';
    });
    await expect(page.locator(selectors.keybar)).toBeVisible();

    await focusXterm(page);

    const ctrl = page.locator(`${selectors.keybarKey}:has-text("Ctrl")`);
    const alt = page.locator(`${selectors.keybarKey}:has-text("Alt")`);

    // Round 1: Ctrl + IME 'l' → 0x0c, and the helper textarea must be reset so
    // the soft keyboard never gains stale context for later keystrokes.
    await ctrl.tap();
    await imeType(page, 'l');
    await expect.poll(() => hasSentSeq(sent, '\x0c'), { timeout: 3_000 }).toBe(true);
    await expect.poll(() => helperTextareaValue(page), { timeout: 3_000 }).toBe('');

    // Round 2: with the field clean, a second sticky Ctrl works identically.
    await ctrl.tap();
    await imeType(page, 'a');
    await expect.poll(() => hasSentSeq(sent, '\x01'), { timeout: 3_000 }).toBe(true);
    await expect.poll(() => helperTextareaValue(page), { timeout: 3_000 }).toBe('');

    // Alt: IME 'x' after arming → ESC x.
    await alt.tap();
    await imeType(page, 'x');
    await expect.poll(() => hasSentSeq(sent, '\x1bx'), { timeout: 3_000 }).toBe(true);
    await expect.poll(() => helperTextareaValue(page), { timeout: 3_000 }).toBe('');
  } finally {
    server?.stop();
  }
});

/// One GBoard-style keystroke: keydown with keyCode 229, then the IME mutates
/// the textarea and fires an `input` event. xterm emits the value DIFF (its
/// CompositionHelper path), not the keydown — the real path on Android phones.
async function imeType(page: Page, ch: string): Promise<void> {
  await page.evaluate(
    ([textareaSel, char]) => {
      const textarea = document.querySelector(textareaSel);
      if (!(textarea instanceof HTMLTextAreaElement)) {
        throw new Error('xterm helper textarea missing');
      }
      const keydown = new KeyboardEvent('keydown', { bubbles: true, cancelable: true });
      Object.defineProperty(keydown, 'keyCode', { get: () => 229 });
      Object.defineProperty(keydown, 'key', { get: () => 'Unidentified' });
      textarea.dispatchEvent(keydown);
      textarea.value += char;
      textarea.dispatchEvent(
        new InputEvent('input', {
          bubbles: true,
          composed: true,
          inputType: 'insertText',
          data: char
        })
      );
    },
    [selectors.xtermHelperTextarea, ch] as const
  );
  // The diff emission runs on a macrotask (setTimeout 0) inside xterm.
  await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 20)));
}

async function helperTextareaValue(page: Page): Promise<string | null> {
  return page.evaluate((textareaSel) => {
    const textarea = document.querySelector(textareaSel);
    return textarea instanceof HTMLTextAreaElement ? textarea.value : null;
  }, selectors.xtermHelperTextarea);
}

async function focusXterm(page: Page): Promise<void> {
  const focused = await page.evaluate((textareaSel) => {
    const textarea = document.querySelector(textareaSel);
    if (!(textarea instanceof HTMLElement)) {
      return false;
    }
    textarea.focus();
    return document.activeElement === textarea;
  }, selectors.xtermHelperTextarea);
  expect(focused, 'xterm helper textarea could not be focused').toBe(true);
}

async function assertXtermFocused(page: Page, label: string): Promise<void> {
  const state = await page.evaluate((textareaSel) => {
    const textarea = document.querySelector(textareaSel);
    const active = document.activeElement;
    return {
      ok: textarea !== null && active === textarea,
      activeTag: active?.tagName ?? null,
      activeClass: active?.className ?? null
    };
  }, selectors.xtermHelperTextarea);
  expect(state.ok, `${label} moved focus away from xterm: ${JSON.stringify(state)}`).toBe(true);
}

function hasSentSeq(frames: readonly Buffer[], seq: string): boolean {
  const needle = Buffer.from(seq, 'latin1');
  return frames.some((frame) => frame.includes(needle));
}
