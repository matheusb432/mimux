import { expect, test } from '@playwright/test';

import { builtAppSkipReason, startSappServe, type StartedSappServe } from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const port = 7703;
const skipReason = builtAppSkipReason();
test.skip(skipReason !== undefined, skipReason ?? '');

type CardClip = {
  readonly index: number;
  readonly text: string;
  readonly clientHeight: number;
  readonly scrollHeight: number;
};

test('terminal settings cards keep their full height inside the scroll body', async ({ page }) => {
  let server: StartedSappServe | undefined;
  try {
    server = await startSappServe({ port });
    await page.setViewportSize({ width: 390, height: 844 });

    await page.goto(`http://127.0.0.1:${port}/`, { waitUntil: 'domcontentloaded' });
    await page.locator(selectors.summaryTabButton).click();
    await page.getByRole('button', { name: 'Settings' }).click();
    await page.locator(selectors.terminalSettingsRow).click();
    await expect(page.locator(selectors.appTitle).filter({ hasText: 'Terminal' })).toBeVisible();

    const clippedCards = await page.evaluate<CardClip[]>(() =>
      Array.from(document.querySelectorAll<HTMLElement>('.settings-tgroup'))
        .map((card, index) => ({
          index,
          text: card.textContent?.replace(/\s+/g, ' ').trim() ?? '',
          clientHeight: card.clientHeight,
          scrollHeight: card.scrollHeight
        }))
        .filter((card) => card.scrollHeight > card.clientHeight + 1)
    );

    expect(clippedCards).toEqual([]);
  } finally {
    server?.stop();
  }
});
