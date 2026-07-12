# Browser Smoke Tests

This directory owns the first-party browser harness. All repo-owned harness code is TypeScript (`*.spec.ts` and `support/**/*.ts`) and runs through Playwright Test with `tsc --noEmit` as the type gate.

JavaScript audit:

- `tests/browser/**/*.ts` is the typed first-party browser test harness.
- `crates/client/pwa/pwa-register.js` and `crates/client/pwa/sw.js` are first-party browser runtime assets copied/served by Trunk and covered by `pwa-static.spec.ts`.
- `crates/client/assets/vendor/xterm/*.js` are vendored xterm runtime assets.
- No first-party browser harness `.js` or `.mjs` files should remain in the repo.
