//! Evidence artifacts.
//!
//! Evidence is human-inspectable proof of what a run did, never the assertion
//! mechanism. Each spec leaves a final screenshot under
//! the injected test-execution evidence directory. Standalone runs fall back
//! to `.artifacts/e2e/<outcome>/<engine>/<spec>.png`. Failures always keep
//! screenshots; passes keep them only when evidence is requested, so the fast
//! local loop writes nothing on success.
//!
//! The engine directory is what keeps the second engine of a two-engine run
//! from overwriting the first engine's files.

use std::{ffi::OsString, path::PathBuf};

use anyhow::{Context as _, Result};
use playwright_rs::protocol::{Animations, Caret, Page, ScreenshotOptions};

use crate::browser::{Engine, Session};

const EVIDENCES_OUTPUT_PATH_ENV: &str = "TEST_EVIDENCES_OUTPUT_PATH";
const EVIDENCE_OUTPUT_PATH_ENV: &str = "MIMUX_E2E_EVIDENCE_OUTPUT_PATH";
const EVIDENCE_OUTPUT_PATH_DEFAULT: &str = ".artifacts/e2e";

/// Whether passing specs should also leave evidence behind.
#[must_use]
pub fn requested() -> bool {
    std::env::var_os(EVIDENCES_OUTPUT_PATH_ENV).is_some()
}

/// One spec's evidence recorder.
pub struct Recording {
    page: Page,
    spec: String,
}

impl Recording {
    /// Creates a screenshot recorder for `spec`.
    #[must_use]
    pub fn new(session: &Session, spec: &str) -> Self {
        Self {
            page: session.page.clone(),
            spec: spec.to_owned(),
        }
    }

    /// Writes the spec's evidence and returns the files written, or discards it
    /// when the spec passed and evidence was not requested.
    ///
    /// # Errors
    ///
    /// Returns an error when evidence cannot be written for a passing spec. A
    /// failing spec's screenshot is best-effort: a page the spec already broke
    /// must not mask the failure being reported.
    pub async fn finish(self, passed: bool) -> Result<Vec<PathBuf>> {
        if passed && !requested() {
            return Ok(Vec::new());
        }

        let directory = artifact_root()
            .join(if passed { "success" } else { "fail" })
            .join(Engine::from_env().name());
        std::fs::create_dir_all(&directory)
            .with_context(|| format!("creating {}", directory.display()))?;

        let mut written = Vec::with_capacity(1);
        let screenshot = directory.join(format!("{}.png", self.spec));
        match self.page.screenshot_to_file(&screenshot, stable()).await {
            Ok(_) => written.push(screenshot),
            Err(error) if passed => {
                return Err(error).with_context(|| format!("writing {}", screenshot.display()));
            }
            Err(error) => eprintln!("{}: screenshot unavailable: {error}", self.spec),
        }
        Ok(written)
    }
}

fn artifact_root() -> PathBuf {
    artifact_root_from(std::env::var_os(EVIDENCE_OUTPUT_PATH_ENV))
}

fn artifact_root_from(configured: Option<OsString>) -> PathBuf {
    let root = configured.map_or_else(
        || PathBuf::from(EVIDENCE_OUTPUT_PATH_DEFAULT),
        PathBuf::from,
    );
    if root.is_absolute() {
        root
    } else {
        crate::repo_root().join(root)
    }
}

/// Screenshot options that hold the page still: no running animation, no
/// blinking caret, so two runs of one spec stay comparable.
fn stable() -> ScreenshotOptions {
    ScreenshotOptions::builder()
        .animations(Animations::Disabled)
        .caret(Caret::Hide)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_output_path_replaces_the_standalone_fallback() {
        let configured = PathBuf::from("/tmp/mimux-evidence");

        assert_eq!(
            artifact_root_from(Some(configured.clone().into_os_string())),
            configured
        );
        assert_eq!(
            artifact_root_from(None),
            crate::repo_root().join(EVIDENCE_OUTPUT_PATH_DEFAULT)
        );
    }
}
