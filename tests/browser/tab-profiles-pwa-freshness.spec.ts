import { expect, test } from '@playwright/test';
import {
  activeTabProfileFixture,
  builtAppSkipReason,
  startSappServe,
  type StartedSappServe
} from './support/sapp-serve.js';

const port = 7703;
const origin = `http://127.0.0.1:${port}`;
const skipReason = builtAppSkipReason();
test.skip(skipReason !== undefined, skipReason ?? '');

type TabProfile = { name: string; tabs: string[] };
type TabProfilesConfig = { active_profile: string | null; profiles: TabProfile[] };

async function readProfilesThroughPage(page: import('@playwright/test').Page): Promise<string[]> {
  const config = await page.evaluate<TabProfilesConfig>(() =>
    fetch('/tab-profiles', { cache: 'no-store' }).then((r) => r.json())
  );
  return config.profiles.map((p) => p.name);
}

// The service worker must never let a device show a stale profile list: profiles
// live on the server (shared across devices), so a profile created elsewhere has
// to appear on the next fetch. A cache-first SW that pins `/tab-profiles` is the
// device-specific-divergence bug the phone hit.
test('service worker serves fresh /tab-profiles after another device writes', async ({ page }) => {
  let server: StartedSappServe | undefined;
  try {
    const xdgConfigHome = activeTabProfileFixture('work', []);
    server = await startSappServe({ port, xdgConfigHome });

    await page.goto(`${origin}/`, { waitUntil: 'domcontentloaded' });

    // Wait until the SW actually controls the page — only then does it intercept
    // the app's fetches (interception is what the bug depends on).
    await page.waitForFunction(async () => {
      await navigator.serviceWorker?.ready;
      return navigator.serviceWorker?.controller != null;
    });

    // Prime whatever cache the SW would populate for the API GET.
    expect(await readProfilesThroughPage(page)).toEqual(['work']);

    // Another device (e.g. the desktop browser) adds a profile straight to the
    // server, bypassing this page's SW entirely.
    const next: TabProfilesConfig = {
      active_profile: 'work',
      profiles: [
        { name: 'work', tabs: [] },
        { name: 'personal', tabs: [] }
      ]
    };
    const put = await fetch(`${origin}/tab-profiles`, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(next)
    });
    expect(put.ok).toBe(true);

    // The phone must now see the new profile. A cache-first SW returns the pinned
    // ['work'] here and this fails — which is exactly the reported symptom.
    expect(await readProfilesThroughPage(page)).toContain('personal');
  } finally {
    server?.stop();
  }
});
