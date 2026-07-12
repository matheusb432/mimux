import { expect, test } from '@playwright/test';
import {
  activeTabProfileFixture,
  builtAppSkipReason,
  startSappServe,
  type StartedSappServe
} from './support/sapp-serve.js';
import { selectors } from './support/selectors.js';

const port = 7700;
const skipReason = builtAppSkipReason();
test.skip(skipReason !== undefined, skipReason ?? '');

type TabProfile = { name: string; tabs: string[] };
type TabProfilesConfig = { active_profile: string | null; profiles: TabProfile[] };

async function profileTabsThroughPage(
  page: import('@playwright/test').Page,
  name: string
): Promise<string[]> {
  const config = await page.evaluate<TabProfilesConfig>(() =>
    fetch('/tab-profiles', { cache: 'no-store' }).then((r) => r.json())
  );
  return config.profiles.find((profile) => profile.name === name)?.tabs ?? [];
}

test('a profile added via the dialog is visible the moment it closes, and delete asks first', async ({
  page
}) => {
  let server: StartedSappServe | undefined;
  try {
    const xdgConfigHome = activeTabProfileFixture('work', ['proj-a']);
    server = await startSappServe({ port, xdgConfigHome });

    await page.goto(`http://127.0.0.1:${port}/`, { waitUntil: 'domcontentloaded' });
    await page.locator(selectors.summaryTabButton).click();
    await page.getByRole('button', { name: 'Settings' }).click();
    await page.locator('button:has-text("Tab profiles")').click();
    await expect(page.getByRole('button', { name: /^work/ })).toBeVisible();

    // Regression guard: the add dialog must be gone (not just the row present)
    // the instant a profile is added — a lingering dialog is what left a
    // just-created profile hidden behind the open keyboard/overlay before.
    await page.locator('button:has-text("New profile")').click();
    await page.locator('input[placeholder="e.g. work"]').fill('personal');
    await page.locator('button:has-text("Add")').click();
    await expect(page.getByRole('button', { name: /^personal/ })).toBeVisible();
    // The confirmed write raises a success toast (feature: never silent).
    await expect(page.getByText('Added "personal"')).toBeVisible();
    await expect(page.locator('[role="dialog"]')).toHaveCount(0);

    // Delete requires a confirm step — a plain tap must not remove the profile.
    await page.getByRole('button', { name: /^work/ }).click();
    await page.getByRole('button', { name: 'Delete profile' }).click();
    await expect(page.locator('text=Delete "work"?')).toBeVisible();
    await page.locator('button:has-text("Cancel")').click();
    await expect(page.getByRole('button', { name: /^work/ })).toBeVisible();
  } finally {
    server?.stop();
  }
});

test('profile tab order can be adjusted from settings', async ({ page }) => {
  let server: StartedSappServe | undefined;
  try {
    const xdgConfigHome = activeTabProfileFixture('work', ['proj-a', 'proj-b', 'proj-c']);
    server = await startSappServe({ port: 7702, xdgConfigHome });

    await page.goto(`http://127.0.0.1:7702/`, { waitUntil: 'domcontentloaded' });
    await page.locator(selectors.summaryTabButton).click();
    await page.getByRole('button', { name: 'Settings' }).click();
    await page.locator('button:has-text("Tab profiles")').click();

    await page.locator('button:has-text("New profile")').click();
    await page.locator('input[placeholder="e.g. work"]').fill('personal');
    await page.locator('button:has-text("Add")').click();

    const work = page.getByRole('button', { name: /^work/ });
    const personal = page.getByRole('button', { name: /^personal/ });
    await work.click();
    await expect(work).toHaveAttribute('aria-expanded', 'true');

    await page.getByRole('button', { name: 'Move proj-b up' }).click();
    await expect(page.getByText('Moved "proj-b"')).toBeVisible();
    expect(await profileTabsThroughPage(page, 'work')).toEqual(['proj-b', 'proj-a', 'proj-c']);

    await expect(work).toHaveAttribute('aria-expanded', 'true');
    await page.getByRole('button', { name: 'Remove proj-a from work' }).click();
    await expect(page.getByText('Removed "proj-a"')).toBeVisible();
    await page.getByRole('button', { name: 'Move proj-c up' }).click();
    await expect(page.getByText('Moved "proj-c"')).toBeVisible();
    expect(await profileTabsThroughPage(page, 'work')).toEqual(['proj-c', 'proj-b']);

    await personal.click();
    await expect(personal).toHaveAttribute('aria-expanded', 'true');
    await expect(work).toHaveAttribute('aria-expanded', 'false');
  } finally {
    server?.stop();
  }
});

test('adding a duplicate name warns and keeps the dialog open', async ({ page }) => {
  let server: StartedSappServe | undefined;
  try {
    const xdgConfigHome = activeTabProfileFixture('work', ['proj-a']);
    server = await startSappServe({ port: 7701, xdgConfigHome });

    await page.goto(`http://127.0.0.1:7701/`, { waitUntil: 'domcontentloaded' });
    await page.locator(selectors.summaryTabButton).click();
    await page.getByRole('button', { name: 'Settings' }).click();
    await page.locator('button:has-text("Tab profiles")').click();
    await expect(page.getByRole('button', { name: /^work/ })).toBeVisible();

    await page.locator('button:has-text("New profile")').click();
    await page.locator('input[placeholder="e.g. work"]').fill('work');
    await page.locator('button:has-text("Add")').click();

    // A warning toast explains the reject; the dialog stays open (no silent no-op).
    await expect(page.getByText(/already exists/)).toBeVisible();
    await expect(page.locator('[role="dialog"]')).toHaveCount(1);
  } finally {
    server?.stop();
  }
});
