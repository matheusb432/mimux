import { expect, test } from '@playwright/test';

import { builtAppSkipReason, richSessionFixture, startSappServe, type StartedSappServe } from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const port = 7699;
const url = `http://127.0.0.1:${port}`;
const skipReason = builtAppSkipReason();

test.skip(skipReason !== undefined, skipReason ?? '');

test('rich feed and terminal picker render without spawning a terminal', async ({ page }) => {
  let server: StartedSappServe | undefined;
  try {
    server = await startSappServe({ port, xdgStateHome: richSessionFixture('demo') });
    await page.setViewportSize({ width: 390, height: 844 });

    page.on('console', (message) => {
      if (message.type() === 'error') {
        console.log(`[browser console error] ${message.text()}`);
      }
    });

    await page.goto(url, { waitUntil: 'domcontentloaded' });

    await page.locator(selectors.summaryTabButton).click();
    // Scope to the fixture session by name: real, unrelated live zellij
    // sessions on the test machine also render as sess- buttons and would
    // trip a Playwright strict-mode violation on the unscoped locator. Filter
    // on the h3 name, not the button's full text (which also carries agent/
    // mode/status pills), so an unrelated session can't false-positive-match.
    const demoSessionButton = page
      .locator(selectors.sessionButton)
      .filter({ has: page.locator('h3').filter({ hasText: /^demo$/ }) });

    // Terminal settings expose shortcut move boundaries as disabled controls
    // rather than clicks that surface a repair warning.
    await page.getByRole('button', { name: 'Settings' }).click();
    await expect(page.locator(selectors.appTitle).filter({ hasText: 'Settings' })).toBeVisible();
    await page.locator(selectors.terminalSettingsRow).click();
    await expect(page.locator(selectors.appTitle).filter({ hasText: 'Terminal' })).toBeVisible();

    await expect(page.getByRole('button', { name: 'Move Esc up' })).toBeDisabled();
    await expect(page.getByRole('button', { name: 'Move Esc down' })).toBeEnabled();
    await page.getByRole('button', { name: 'Move End down' }).scrollIntoViewIfNeeded();
    await expect(page.getByRole('button', { name: 'Move Home up' })).toBeEnabled();
    await expect(page.getByRole('button', { name: 'Move End down' })).toBeDisabled();

    await page.getByRole('button', { name: 'Settings' }).click();
    await expect(page.locator(selectors.appTitle).filter({ hasText: 'Settings' })).toBeVisible();
    await page.locator(selectors.appbarNav).click();

    await expect(demoSessionButton).toBeVisible();
    await demoSessionButton.click();
    await expect(page.locator(selectors.appTitle)).toHaveText('demo');

    await expect.poll(async () => page.locator(selectors.step).count()).toBeGreaterThanOrEqual(2);
    await expect(page.locator(selectors.feedLine).filter({ hasText: 'Run the buggy add' })).toBeVisible();

    await expect(page.locator(selectors.deletedHunkLine)).toContainText('a - b');
    await expect(page.locator(selectors.addedHunkLine)).toContainText('a + b');
    await expect(page.locator(selectors.caret)).toHaveCount(0);

    await page.locator(selectors.terminalTabButton).click();
    await expect(page.locator(selectors.terminalPickerEyebrow).filter({ hasText: 'tabs' })).toBeVisible();
    await expect(page.getByText('no tabs yet — open a new shell below')).toBeVisible();

    // "+ new shell" opens a fresh ad-hoc shell directly; the terminal's back
    // button returns to the tabs view.
    await page.getByRole('button', { name: '+ new shell' }).click();
    await expect(page.locator(selectors.termHost)).toBeVisible();
    await page.getByRole('button', { name: 'Terminal sessions' }).click();
    await expect(page.locator(selectors.terminalPickerEyebrow).filter({ hasText: 'tabs' })).toBeVisible();

    // Back to the session to exercise the new "Open Terminal" action. Navigating
    // into Route::Term unmounts the bottom TabBar (app.rs), so this must be last.
    await page.getByRole('button', { name: 'Summary' }).click();
    await demoSessionButton.click();
    await expect(page.locator(selectors.appTitle)).toHaveText('demo');

    await page.locator(selectors.openTerminalButton).click();
    await expect(page.locator(selectors.termHost)).toBeVisible();
  } finally {
    server?.stop();
  }
});
