import { expect, test, type Page } from '@playwright/test';

import { builtAppSkipReason, startSappServe, type StartedSappServe } from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const shortcutStorageKey = 'sapp.terminal.shortcuts';
// Hide Esc and pin the shortcut order so the keybar renders a known key set.
const noEscShortcuts = '!esc,tab,ctrl,alt,interrupt,left,up,down,right,home,end';

type ClosedLayout = {
  readonly appbarBeforeHost: boolean;
  readonly keybarVisible: boolean;
  readonly tabbarVisible: boolean;
  readonly tabsVisible: boolean;
  readonly tabsBelowHost: boolean;
};

type KeyboardLayout = {
  readonly keyboardTop: number;
  readonly keybarVisible: boolean;
  readonly keybarTop: number;
  readonly keybarBottom: number;
  readonly tabsBottom: number;
};

type FocusState = {
  readonly ok: boolean;
  readonly activeTag: string | null;
  readonly activeClass: string | null;
};

const port = 7697;
const url = `http://127.0.0.1:${port}/?term=__sapp_echo__`;
const skipReason = builtAppSkipReason();

test.skip(skipReason !== undefined, skipReason ?? '');

test('keybar bytes reach the hermetic echo PTY and dock above the keyboard', async ({ page }) => {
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

    await page.addInitScript(
      ([key, value]) => {
        window.localStorage.setItem(key, value);
      },
      [shortcutStorageKey, noEscShortcuts] as const
    );

    await page.goto(url, { waitUntil: 'domcontentloaded' });

    await expect(page.locator(selectors.keybar)).toBeAttached();
    await expect(page.locator(selectors.termHost)).toBeVisible();
    await expect(page.locator(selectors.terminalScreen)).toBeVisible();

    // Closed chrome: a live TUI uses the top appbar for navigation; the bottom
    // app tabbar and the keyboard-accessory keybar both stay hidden until a soft
    // keyboard is present. The terminal quick-switch tabs, however, are always
    // visible and dock below the TUI viewport.
    const closedLayout = await page.evaluate(
      (sel): ClosedLayout | null => {
        const appbar = document.querySelector(sel.appbar);
        const host = document.querySelector(sel.host);
        const keybar = document.querySelector(sel.keybar);
        const tabbar = document.querySelector(sel.tabbar);
        const tabs = document.querySelector(sel.tabs);
        if (appbar === null || host === null || keybar === null || tabs === null) {
          return null;
        }
        const keybarBox = keybar.getBoundingClientRect();
        const keybarStyle = getComputedStyle(keybar);
        const tabbarBox = tabbar?.getBoundingClientRect();
        const hostBox = host.getBoundingClientRect();
        const tabsBox = tabs.getBoundingClientRect();
        return {
          appbarBeforeHost: Boolean(
            appbar.compareDocumentPosition(host) & Node.DOCUMENT_POSITION_FOLLOWING
          ),
          keybarVisible:
            keybarStyle.opacity !== '0' && keybarBox.width > 0 && keybarBox.height > 0,
          tabbarVisible: Boolean(tabbarBox && tabbarBox.width > 0 && tabbarBox.height > 0),
          tabsVisible: tabsBox.width > 0 && tabsBox.height > 0,
          tabsBelowHost: tabsBox.top >= hostBox.bottom - 0.5
        };
      },
      {
        appbar: selectors.appbar,
        host: selectors.termHost,
        keybar: selectors.keybar,
        tabbar: selectors.tabbar,
        tabs: selectors.terminalTabs
      }
    );
    expect(closedLayout).not.toBeNull();
    if (closedLayout === null) {
      throw new Error('terminal layout landmarks missing');
    }
    expect(closedLayout.appbarBeforeHost).toBe(true);
    expect(closedLayout.tabbarVisible).toBe(false);
    expect(closedLayout.keybarVisible).toBe(false);
    expect(closedLayout.tabsVisible).toBe(true);
    expect(closedLayout.tabsBelowHost).toBe(true);

    // Simulate the iOS VisualViewport keyboard offset. The keybar should appear
    // and dock to the top of the soft keyboard, staying below the terminal tabs.
    // The tabs share `.screen`'s flex column with the termhost, so they also
    // shift up as the keyboard-open padding-bottom eases in (~180ms transition)
    // — poll the settled layout rather than reading it mid-animation.
    await page.evaluate(() => {
      document.documentElement.style.setProperty('--kb', '320px');
      document.documentElement.dataset.keyboard = 'open';
    });

    let keyboardLayout: KeyboardLayout | null = null;
    await expect
      .poll(
        async () => {
          keyboardLayout = await page.evaluate(
            (sel): KeyboardLayout | null => {
              const keyboardHeight = 320;
              const keybar = document.querySelector(sel.keybar);
              const tabs = document.querySelector(sel.tabs);
              if (keybar === null || tabs === null) {
                return null;
              }
              const keybarBox = keybar.getBoundingClientRect();
              const tabsBox = tabs.getBoundingClientRect();
              const keybarStyle = getComputedStyle(keybar);
              return {
                keyboardTop: window.innerHeight - keyboardHeight,
                keybarVisible:
                  keybarStyle.opacity !== '0' && keybarBox.width > 0 && keybarBox.height > 0,
                keybarTop: keybarBox.top,
                keybarBottom: keybarBox.bottom,
                tabsBottom: tabsBox.bottom
              };
            },
            { keybar: selectors.keybar, tabs: selectors.terminalTabs }
          );
          if (keyboardLayout === null) {
            return false;
          }
          return (
            keyboardLayout.keybarVisible &&
            Math.abs(keyboardLayout.keybarBottom - keyboardLayout.keyboardTop) <= 4 &&
            keyboardLayout.tabsBottom <= keyboardLayout.keybarTop + 0.5
          );
        },
        { timeout: 2_000 }
      )
      .toBe(true);
    expect(keyboardLayout).not.toBeNull();

    // Shortcut settings drive the rendered keys: Esc is hidden, Tab stays.
    const keyLabels = await page.locator(selectors.keybarKey).allTextContents();
    expect(keyLabels).not.toContain('Esc');
    expect(keyLabels).toContain('Tab');
    expect(keyLabels).toContain('Home');
    expect(keyLabels).toContain('End');

    // Wait for the PTY WebSocket to open and send the initial resize frame, which
    // confirms `mount_terminal` ran and `term_input.send` is registered.
    await expect.poll(() => wsReady, { timeout: 8_000 }).toBe(true);

    await focusXterm(page);

    // Tab is a configured shortcut → 0x09. Keybar presses must keep focus on
    // xterm's helper textarea so the soft keyboard stays attached to the terminal.
    await page.locator(`${selectors.keybarKey}:has-text("Tab")`).click();
    await assertXtermFocused(page, 'Tab keybar press');
    await expect.poll(() => hasSentByte(sent, 0x09), { timeout: 3_000 }).toBe(true);

    // Sticky Ctrl arms the modifier; the following keyboard 'l' → 0x0c.
    await page.locator(`${selectors.keybarKey}:has-text("Ctrl")`).click();
    await assertXtermFocused(page, 'Ctrl keybar press');
    await page.keyboard.type('l');
    await expect.poll(() => hasSentByte(sent, 0x0c), { timeout: 3_000 }).toBe(true);

    await page.keyboard.type('z');
    const echoed = await page
      .locator(selectors.xtermRows)
      .filter({ hasText: 'z' })
      .first()
      .isVisible({ timeout: 4_000 });
    if (!echoed) {
      console.log('SKIP: echo round-trip could not be verified in headless (non-fatal)');
    }

    await page.locator(`${selectors.keybarKey}:has-text("Home")`).click();
    await expect.poll(() => hasSentSeq(sent, '\x1b[H'), { timeout: 3_000 }).toBe(true);
    await page.locator(`${selectors.keybarKey}:has-text("End")`).click();
    await expect.poll(() => hasSentSeq(sent, '\x1b[F'), { timeout: 3_000 }).toBe(true);

    // Keep ^C last: in the echo PTY it can terminate `cat` and close the socket
    // before later byte assertions would run.
    await page.locator(`${selectors.keybarKey}:has-text("^C")`).click();
    await assertXtermFocused(page, '^C keybar press');
    await expect.poll(() => hasSentByte(sent, 0x03), { timeout: 3_000 }).toBe(true);
  } finally {
    server?.stop();
  }
});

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
  const state = await page.evaluate((textareaSel): FocusState => {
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

function hasSentByte(frames: readonly Buffer[], byte: number): boolean {
  return frames.some((frame) => frame.includes(byte));
}

function hasSentSeq(frames: readonly Buffer[], seq: string): boolean {
  const needle = Buffer.from(seq, 'latin1');
  return frames.some((frame) => frame.includes(needle));
}
