import { expect, test } from '@playwright/test';

import { builtAppSkipReason, richSessionFixture, startSappServe, type StartedSappServe } from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const port = 7698;
const url = `http://127.0.0.1:${port}`;
const skipReason = builtAppSkipReason();

test.skip(skipReason !== undefined, skipReason ?? '');

test('picker opens the fixture session and renders its prompt feed', async ({ page }) => {
  let server: StartedSappServe | undefined;
  try {
    server = await startSappServe({ port, xdgStateHome: richSessionFixture('demo') });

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
    await expect(demoSessionButton).toBeVisible();
    await expect(demoSessionButton.locator('h3')).toHaveText('demo');

    await demoSessionButton.click();
    await expect(page.locator(selectors.appTitle)).toHaveText('demo');
    await expect(page.locator(selectors.connectionPill)).toBeVisible();
    await expect(page.locator(selectors.promptMarker).first()).toBeVisible();
  } finally {
    server?.stop();
  }
});
