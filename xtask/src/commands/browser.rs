// Migrates tests/browser/install-and-smoke.sh (task-8 shell→xtask migration).
//
// The real npm/npx/node/playwright run is the CERTIFICATION BOUNDARY — no live network
// or browser in unit tests. The install-decision logic is pure and injected-closure-tested.

use std::{path::Path, process::Command as Proc};

use anyhow::{Result, bail};

// ── constants pinned from the shell script ─────────────────────────────────────

/// Expected line in `npx playwright install --list` output confirming the right version.
/// Playwright >= 1.60 is required: Node 24.16 + older playwright deadlocks on yauzl
/// mid-extraction (nodejs/node#63487, microsoft/playwright#40998). Keep pinned.
const PLAYWRIGHT_VERSION_LINE: &str = "Playwright version: 1.60.0";
/// Chromium build number baked into playwright 1.60.0.
const CHROMIUM_LINE: &str = "chromium-1223";
/// Headless-shell build number baked into playwright 1.60.0.
const CHROMIUM_SHELL_LINE: &str = "chromium_headless_shell-1223";
/// Maximum install attempts before giving up (mirrors the shell's `max=4`).
const MAX_INSTALL_ATTEMPTS: u32 = 4;
/// Browser smoke specs run by `xtask test-browser`, in cheapest-to-richest order.
const BROWSER_SMOKES: &[&str] = &[
    "pwa-static.spec.ts",
    "r2-app.spec.ts",
    "r3-app.spec.ts",
    "tracked-only-session.spec.ts",
    "files-tab.spec.ts",
    "shared-tab-headers.spec.ts",
    "terminal-touch.spec.ts",
    "terminal-switch-stress.spec.ts",
    "terminal-reconnect-on-resume.spec.ts",
    "terminal-attach-close.spec.ts",
    "terminal-new-shell.spec.ts",
    "keybar-roundtrip.spec.ts",
    "keybar-sticky-modifiers.spec.ts",
    "tab-profiles.spec.ts",
    "tab-profiles-pwa-freshness.spec.ts",
    "terminal-settings-layout.spec.ts",
    "tab-profiles-settings.spec.ts",
];

// ── pure helpers (injected-closure-tested) ─────────────────────────────────────

/// Return `true` when the output of `npx playwright install --list` contains all three
/// expected strings for the pinned playwright 1.60.0 + chromium 1223 combination.
pub(crate) fn playwright_chromium_cached(list_output: &str) -> bool {
    list_output.contains(PLAYWRIGHT_VERSION_LINE)
        && list_output.contains(CHROMIUM_LINE)
        && list_output.contains(CHROMIUM_SHELL_LINE)
}

/// Outcome of the install-decision helper.
#[derive(Debug, PartialEq)]
pub(crate) enum InstallOutcome {
    /// Cache was already present; install was skipped.
    AlreadyCached,
    /// Install succeeded on the given attempt number.
    Installed { attempt: u32 },
    /// All `max_attempts` failed/stalled.
    Failed,
}

/// Decide whether to run `playwright install chromium`, with retry up to `max_attempts`.
///
/// `check_cache` — calls `npx playwright install --list` and returns its stdout.
/// `try_install` — runs one timed install attempt; returns `true` on success.
///
/// Mirrors the shell logic exactly:
/// - cache present  → `AlreadyCached`
/// - cache missing  → try install; on success → `Installed { attempt }`; on all failures → `Failed`
pub(crate) fn decide_install(
    check_cache: &dyn Fn() -> String,
    try_install: &dyn Fn() -> bool,
    max_attempts: u32,
) -> InstallOutcome {
    let output = check_cache();
    if playwright_chromium_cached(&output) {
        return InstallOutcome::AlreadyCached;
    }
    let mut attempt = 1u32;
    loop {
        if try_install() {
            return InstallOutcome::Installed { attempt };
        }
        if attempt >= max_attempts {
            return InstallOutcome::Failed;
        }
        attempt += 1;
        eprintln!("install stalled or failed; retrying ({attempt}/{max_attempts})...");
    }
}

// ── verb entrypoint ────────────────────────────────────────────────────────────

/// Run `xtask test-browser`: idempotent npm install, playwright Chromium install with
/// flake-guard retry, then the typed browser smoke specs. Migrates
/// `tests/browser/install-and-smoke.sh`.
pub fn exec(browser_dir: &Path) -> Result<()> {
    // Unconditional: picks up playwright version changes in package.json.
    let status = Proc::new("npm")
        .arg("install")
        .current_dir(browser_dir)
        .status()?;
    if !status.success() {
        bail!("npm install failed");
    }

    let dir = browser_dir.to_path_buf();
    let dir2 = dir.clone();

    let outcome = decide_install(
        // check_cache: capture `npx playwright install --list` stdout + stderr
        &|| {
            Proc::new("npx")
                .args(["playwright", "install", "--list"])
                .current_dir(&dir)
                .output()
                // The shell uses `|| true` so ignore errors; empty string → cache absent.
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default()
        },
        // try_install: one timed attempt (mirrors `timeout --kill-after=30 300 npx playwright
        // install chromium`)
        &|| {
            Proc::new("timeout")
                .args([
                    "--kill-after=30",
                    "300",
                    "npx",
                    "playwright",
                    "install",
                    "chromium",
                ])
                .current_dir(&dir2)
                .status()
                .is_ok_and(|s| s.success())
        },
        MAX_INSTALL_ATTEMPTS,
    );

    match outcome {
        InstallOutcome::AlreadyCached => {
            println!("playwright chromium cache already present; skipping install");
        }
        InstallOutcome::Installed { attempt } => {
            println!("playwright chromium installed (attempt {attempt})");
        }
        InstallOutcome::Failed => {
            bail!("playwright install failed/stalled after {MAX_INSTALL_ATTEMPTS} attempts");
        }
    }

    let status = Proc::new("npm")
        .args(["run", "typecheck"])
        .current_dir(browser_dir)
        .status()?;
    if !status.success() {
        bail!("npm run typecheck failed");
    }

    // Run the browser smokes from cheapest/static to full app flows.
    for smoke in BROWSER_SMOKES {
        let status = Proc::new("npx")
            .args(["playwright", "test", smoke])
            .current_dir(browser_dir)
            .status()?;
        if !status.success() {
            bail!("playwright test {smoke} failed");
        }
    }

    crate::proc::result("test-browser", "PASS");
    Ok(())
}

// ── unit tests ─────────────────────────────────────────────────────────────────
// All hermetic: no real npm/npx/node/network. The injected closures are fakes.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_smokes_include_the_pwa_contract_first() {
        assert_eq!(BROWSER_SMOKES[0], "pwa-static.spec.ts");
        assert!(BROWSER_SMOKES.contains(&"r2-app.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"r3-app.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"tracked-only-session.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"files-tab.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"shared-tab-headers.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"terminal-touch.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"terminal-switch-stress.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"terminal-attach-close.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"terminal-new-shell.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"keybar-roundtrip.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"keybar-sticky-modifiers.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"tab-profiles.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"tab-profiles-pwa-freshness.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"terminal-settings-layout.spec.ts"));
        assert!(BROWSER_SMOKES.contains(&"tab-profiles-settings.spec.ts"));
        // Richest last: the settings-screen flow follows every other app smoke.
        assert_eq!(
            BROWSER_SMOKES.last(),
            Some(&"tab-profiles-settings.spec.ts")
        );
    }

    // Full `npx playwright install --list` output when the pinned cache is present
    // (mirrors the stub in spec/browser_install_spec.sh).
    const CACHED_OUTPUT: &str = "\
Playwright version: 1.60.0
  Browsers:
    /home/example/.cache/ms-playwright/chromium-1223
    /home/example/.cache/ms-playwright/chromium_headless_shell-1223
    /home/example/.cache/ms-playwright/ffmpeg-1011
";
    const EMPTY_OUTPUT: &str = "";
    // Only the version + chromium dir, missing the headless-shell dir.
    const PARTIAL_OUTPUT: &str = "\
Playwright version: 1.60.0
  Browsers:
    /home/example/.cache/ms-playwright/chromium-1223
";

    // ── playwright_chromium_cached ──────────────────────────────────────────────

    #[test]
    fn chromium_cached_true_when_all_lines_present() {
        assert!(playwright_chromium_cached(CACHED_OUTPUT));
    }

    #[test]
    fn chromium_cached_false_when_output_empty() {
        assert!(!playwright_chromium_cached(EMPTY_OUTPUT));
    }

    #[test]
    fn chromium_cached_false_when_headless_shell_missing() {
        // Only 2 of the 3 required lines are present.
        assert!(!playwright_chromium_cached(PARTIAL_OUTPUT));
    }

    #[test]
    fn chromium_cached_false_when_version_wrong() {
        let wrong_version = CACHED_OUTPUT.replace("1.60.0", "1.59.0");
        assert!(!playwright_chromium_cached(&wrong_version));
    }

    // ── decide_install — spec/browser_install_spec.sh cases ────────────────────

    // spec case: "skips the flaky Playwright install when the pinned Chromium cache is present"
    #[test]
    fn decide_skips_install_when_cache_present() {
        let outcome = decide_install(
            &|| CACHED_OUTPUT.to_string(),
            // install must NOT be called when cache is already present
            &|| panic!("install closure must not be invoked when cache is present"),
            MAX_INSTALL_ATTEMPTS,
        );
        assert_eq!(outcome, InstallOutcome::AlreadyCached);
    }

    // cache missing → install succeeds on first attempt
    #[test]
    fn decide_installs_when_cache_missing_and_first_attempt_succeeds() {
        let outcome = decide_install(
            &|| EMPTY_OUTPUT.to_string(),
            &|| true, // success on first try
            MAX_INSTALL_ATTEMPTS,
        );
        assert_eq!(outcome, InstallOutcome::Installed { attempt: 1 });
    }

    // cache missing → first attempt fails, second succeeds (flake-guard retry)
    #[test]
    fn decide_retries_on_first_failure_and_succeeds() {
        use std::cell::Cell;
        let calls = Cell::new(0u32);
        let outcome = decide_install(
            &|| EMPTY_OUTPUT.to_string(),
            &|| {
                let n = calls.get() + 1;
                calls.set(n);
                n == 2 // fail on 1st, succeed on 2nd
            },
            MAX_INSTALL_ATTEMPTS,
        );
        assert_eq!(outcome, InstallOutcome::Installed { attempt: 2 });
        assert_eq!(calls.get(), 2);
    }

    // cache missing → all 4 attempts fail → Failed
    #[test]
    fn decide_fails_after_max_attempts_exhausted() {
        use std::cell::Cell;
        let calls = Cell::new(0u32);
        let outcome = decide_install(
            &|| EMPTY_OUTPUT.to_string(),
            &|| {
                calls.set(calls.get() + 1);
                false // always fail
            },
            MAX_INSTALL_ATTEMPTS,
        );
        assert_eq!(outcome, InstallOutcome::Failed);
        // Exactly MAX_INSTALL_ATTEMPTS attempts were made.
        assert_eq!(calls.get(), MAX_INSTALL_ATTEMPTS);
    }

    // max_attempts=1 → exactly one try, then Failed
    #[test]
    fn decide_fails_immediately_with_max_attempts_one() {
        use std::cell::Cell;
        let calls = Cell::new(0u32);
        let outcome = decide_install(
            &|| EMPTY_OUTPUT.to_string(),
            &|| {
                calls.set(calls.get() + 1);
                false
            },
            1,
        );
        assert_eq!(outcome, InstallOutcome::Failed);
        assert_eq!(calls.get(), 1);
    }
}
