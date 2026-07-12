import { expect, test } from '@playwright/test';
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { builtAppSkipReason, startSappServe, type StartedSappServe } from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const port = 7710;
const url = `http://127.0.0.1:${port}`;
const skipReason = builtAppSkipReason();

test.skip(skipReason !== undefined, skipReason ?? '');

/** A hermetic $HOME tree: docs/inner.txt plus a top-level notes.md. */
function filesHomeFixture(): string {
  const home = mkdtempSync(join(tmpdir(), 'sapp-files-home-'));
  mkdirSync(join(home, 'docs'));
  writeFileSync(join(home, 'docs', 'inner.txt'), 'inner file body\n');
  writeFileSync(join(home, 'notes.md'), '# phone notes\n');
  return home;
}

test('the files tab lists home, navigates directories, and views a text file', async ({
  page
}) => {
  let server: StartedSappServe | undefined;
  try {
    const home = filesHomeFixture();
    server = await startSappServe({ port, cwd: home, home });

    await page.goto(url, { waitUntil: 'domcontentloaded' });
    await page.locator(selectors.filesTabButton).click();

    // Home listing: the seeded dir and file are visible, dir first.
    const docsRow = page.locator(selectors.filesRow).filter({ hasText: 'docs/' });
    const notesRow = page.locator(selectors.filesRow).filter({ hasText: 'notes.md' });
    await expect(docsRow).toBeVisible();
    await expect(notesRow).toBeVisible();

    // Navigate into docs/ and open the file in the viewer.
    await docsRow.click();
    const innerRow = page.locator(selectors.filesRow).filter({ hasText: 'inner.txt' });
    await expect(innerRow).toBeVisible();
    await innerRow.click();
    await expect(page.locator(selectors.appTitle)).toHaveText('inner.txt');
    await expect(page.locator(selectors.filesPre)).toContainText('inner file body');

    // Back to the docs listing, then up to home via the ".." row.
    await page.locator(selectors.appbarNav).click();
    await expect(innerRow).toBeVisible();
    await page.locator(selectors.filesRow).filter({ hasText: '..' }).first().click();
    await expect(notesRow).toBeVisible();
  } finally {
    server?.stop();
  }
});
