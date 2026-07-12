import { expect, test } from '@playwright/test';

import { builtAppSkipReason, startSappServe, type StartedSappServe } from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const port = 7711;
const url = `http://127.0.0.1:${port}`;
const skipReason = builtAppSkipReason();

test.skip(skipReason !== undefined, skipReason ?? '');

test('top-level tabs share header spacing and app settings access', async ({ page }) => {
  let server: StartedSappServe | undefined;
  try {
    server = await startSappServe({ port });
    await page.setViewportSize({ width: 390, height: 844 });

    await page.goto(url, { waitUntil: 'domcontentloaded' });

    await expect(page.locator(selectors.appTitle)).toHaveText('Terminal');
    await expect(page.getByRole('button', { name: 'Settings' })).toBeVisible();
    const terminalHeaderBottom = await page.locator(selectors.appbar).evaluate((header) => {
      return header.getBoundingClientRect().bottom;
    });
    const liveTop = await page.locator(selectors.terminalPickerEyebrow).first().evaluate((eyebrow) => {
      return eyebrow.getBoundingClientRect().top;
    });
    expect(liveTop).toBeGreaterThanOrEqual(terminalHeaderBottom);

    await page.getByRole('button', { name: 'Settings' }).click();
    await expect(page.locator(selectors.appTitle)).toHaveText('Settings');
    await page.locator(selectors.appbarNav).click();

    await page.locator(selectors.filesTabButton).click();
    await expect(page.locator(selectors.appbar)).toBeVisible();
    await expect(page.locator(selectors.appTitle)).toHaveText('');
    await expect(page.getByRole('button', { name: 'Search files' })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Files options' })).toBeVisible();

    await page.locator(selectors.summaryTabButton).click();
    await expect(page.locator(selectors.appTitle)).toHaveText('Summary');
    await expect(page.getByRole('button', { name: 'Settings' })).toBeVisible();
  } finally {
    server?.stop();
  }
});

test('terminal TUI routes expose Summary through overflow actions', async ({ page }) => {
  let server: StartedSappServe | undefined;
  try {
    server = await startSappServe({ port: port + 1 });
    await page.goto(`http://127.0.0.1:${port + 1}/?term=__sapp_echo__`, {
      waitUntil: 'domcontentloaded'
    });

    await expect(page.getByRole('button', { name: 'Open agents' })).toHaveCount(0);
    await page.getByRole('button', { name: 'Terminal options' }).click();
    await page.getByRole('button', { name: 'Summary' }).click();
    await expect(page.locator(selectors.appTitle)).toHaveText('Summary');
  } finally {
    server?.stop();
  }
});
