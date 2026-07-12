import { expect, test } from '@playwright/test';
import {
  activeTabProfileFixture,
  builtAppSkipReason,
  startSappServe,
  type StartedSappServe
} from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const port = 7699;
const skipReason = builtAppSkipReason();
test.skip(skipReason !== undefined, skipReason ?? '');

async function visibleTerminalTabs(page: import('@playwright/test').Page): Promise<string[]> {
  return page.locator(selectors.terminalTabItem).evaluateAll((items) =>
    items.map((item) => item.getAttribute('data-tab-name') ?? '')
  );
}

test('profile tabs close on tap and stay in profile order as pinned tabs', async ({ page }) => {
  let server: StartedSappServe | undefined;
  try {
    const xdgConfigHome = activeTabProfileFixture('work', ['before', 'middle', 'after']);
    server = await startSappServe({ port, xdgConfigHome });

    await page.goto(`http://127.0.0.1:${port}/?term=middle`, {
      waitUntil: 'domcontentloaded'
    });
    await expect(page.locator(selectors.termHost)).toBeVisible();
    await expect(page.locator(selectors.terminalTabItem)).toHaveCount(3);
    expect(await visibleTerminalTabs(page)).toEqual(['before', 'middle', 'after']);

    await page.locator(`${selectors.terminalTabItem}[data-tab-name="after"]`).click();
    await expect(page.locator(selectors.termHost)).toBeVisible();

    const middle = page.locator(`${selectors.terminalTabItem}[data-tab-name="middle"]`);
    await expect(middle.getByRole('button', { name: 'Close terminal tab' })).toBeVisible();
    await middle.getByRole('button', { name: 'Close terminal tab' }).click();

    await expect(middle.getByRole('button', { name: 'Close terminal tab' })).toHaveCount(0);
    expect(await visibleTerminalTabs(page)).toEqual(['before', 'middle', 'after']);

    // The picker mirrors the strip: the active profile's tabs, no separate
    // live-session section, and "+ new shell" opens a fresh shell directly.
    await page.getByRole('button', { name: 'Open another terminal' }).click();
    await expect(
      page.locator(selectors.terminalPickerEyebrow).filter({ hasText: 'tabs' })
    ).toBeVisible();
    const pickerTabs = await page
      .locator(selectors.sessionButton)
      .evaluateAll((buttons) => buttons.map((b) => b.getAttribute('data-tab-name') ?? ''));
    expect(pickerTabs).toEqual(['before', 'middle', 'after']);
    await expect(page.locator(selectors.terminalPickerEyebrow).filter({ hasText: 'live' })).toHaveCount(0);

    await page.getByRole('button', { name: '+ new shell' }).click();
    await expect(page.locator(selectors.termHost)).toBeVisible();
  } finally {
    server?.stop();
  }
});
