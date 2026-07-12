import { defineConfig } from '@playwright/test';

// Chromium is the pinned default; SAPP_BROWSER=webkit runs the same specs on
// WebKit to reproduce iOS Safari behavior locally (phone-first app).
const browserName = process.env['SAPP_BROWSER'] === 'webkit' ? 'webkit' : 'chromium';

export default defineConfig({
  testDir: '.',
  testMatch: '**/*.spec.ts',
  fullyParallel: false,
  workers: 1,
  reporter: 'line',
  timeout: 30_000,
  use: {
    browserName,
    headless: true,
    trace: 'retain-on-failure'
  }
});
