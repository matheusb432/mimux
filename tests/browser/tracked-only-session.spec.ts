import { expect, test } from '@playwright/test';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  builtAppSkipReason,
  startSappServe,
  trackedOnlySessionFixture,
  type StartedSappServe
} from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const port = 7700;
const url = `http://127.0.0.1:${port}`;
const skipReason = builtAppSkipReason();
const sessionName = 'tracked-demo';

test.skip(skipReason !== undefined, skipReason ?? '');

test('a tracked session with no transcript renders the TrackedOnly empty state', async ({ page }) => {
  let server: StartedSappServe | undefined;
  try {
    const xdgStateHome = trackedOnlySessionFixture(sessionName);
    const cwd = mkdtempSync(join(tmpdir(), 'sapp-tracked-only-'));
    server = await startSappServe({ port, cwd, xdgStateHome });

    await page.goto(url, { waitUntil: 'domcontentloaded' });
    await page.locator(selectors.summaryTabButton).click();

    const sessionButton = page
      .locator(selectors.sessionButton)
      .filter({ has: page.locator('h3').filter({ hasText: new RegExp(`^${sessionName}$`) }) });
    await expect(sessionButton).toBeVisible();
    await sessionButton.click();

    await expect(page.locator(selectors.appTitle)).toHaveText(sessionName);
    await expect(
      page.getByText('no transcript for this session — open it in Terminal instead')
    ).toBeVisible();
    await expect(page.locator(selectors.openTerminalButton)).toBeVisible();
  } finally {
    server?.stop();
  }
});
