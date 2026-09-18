//! One final screenshot per journey, with accessibility diagnostics on failure.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, ensure};
use playwright_rs::protocol::{Animations, AriaSnapshotOptions, Caret, Page, ScreenshotOptions};

use crate::browser::Engine;

/// Whether passing journeys should leave evidence.
#[must_use]
pub fn requested() -> bool {
    std::env::var_os("MIMUX_E2E_EVIDENCES").is_some()
        || std::env::var_os("TEST_EVIDENCES_OUTPUT_PATH").is_some()
}

/// A journey's final evidence recorder.
pub struct Recording {
    directory: PathBuf,
    spec: String,
}

impl Recording {
    /// Starts a recorder and removes only this journey's previous artifacts.
    pub fn new(engine: Engine, spec: &str) -> Result<Self> {
        ensure!(
            Path::new(spec).file_name().is_some_and(|name| name == spec),
            "evidence name must be one file name: {spec:?}"
        );
        let directory = artifact_root(engine)?;
        for suffix in [".png", ".failed.png", ".failed.aria.json"] {
            match fs::remove_file(directory.join(format!("{spec}{suffix}"))) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error).context("removing previous journey evidence"),
            }
        }
        Ok(Self {
            directory,
            spec: spec.to_owned(),
        })
    }

    /// Captures requested successes and always attempts failure diagnostics.
    /// Capture errors on a failed journey never replace the original failure.
    pub async fn finish(self, page: &Page, passed: bool) -> Result<Vec<PathBuf>> {
        if passed && !requested() {
            return Ok(Vec::new());
        }
        if let Err(error) = fs::create_dir_all(&self.directory) {
            if passed {
                return Err(error)
                    .with_context(|| format!("creating {}", self.directory.display()));
            }
            eprintln!("{}: evidence directory unavailable: {error}", self.spec);
            return Ok(Vec::new());
        }
        let suffix = if passed { ".png" } else { ".failed.png" };
        let screenshot = self.directory.join(format!("{}{suffix}", self.spec));
        let options = ScreenshotOptions::builder()
            .animations(Animations::Disabled)
            .caret(Caret::Hide)
            .timeout(5000.0)
            .build();
        let mut written = Vec::new();
        match page.screenshot_to_file(&screenshot, options).await {
            Ok(_) => written.push(screenshot),
            Err(error) if passed => return Err(error).context("capturing journey evidence"),
            Err(error) => eprintln!("{}: screenshot unavailable: {error}", self.spec),
        }
        if !passed {
            match self.capture_accessibility(page).await {
                Ok(path) => written.push(path),
                Err(error) => {
                    eprintln!("{}: accessibility snapshot unavailable: {error}", self.spec);
                }
            }
        }
        for path in &written {
            eprintln!("evidence: {}", path.display());
        }
        Ok(written)
    }

    async fn capture_accessibility(&self, page: &Page) -> Result<PathBuf> {
        let snapshot = page
            .aria_snapshot_json(AriaSnapshotOptions::default().depth(12).timeout(2000.0))
            .await?;
        let bytes = serde_json::to_vec_pretty(&snapshot)?;
        ensure!(
            bytes.len() <= 512 * 1024,
            "accessibility snapshot exceeded 512 KiB"
        );
        let path = self
            .directory
            .join(format!("{}.failed.aria.json", self.spec));
        fs::write(&path, bytes)?;
        Ok(path)
    }
}

fn artifact_root(engine: Engine) -> Result<PathBuf> {
    let configured = std::env::var_os("MIMUX_E2E_EVIDENCE_OUTPUT_PATH")
        .or_else(|| std::env::var_os("TEST_EVIDENCES_OUTPUT_PATH"));
    let root = configured.map_or_else(
        || {
            PathBuf::from(match engine {
                Engine::Webkit => ".artifacts/e2e",
                Engine::Chromium => ".artifacts/e2e-chromium",
            })
        },
        PathBuf::from,
    );
    if root.is_absolute() {
        Ok(root)
    } else {
        Ok(crate::repo_root().canonicalize()?.join(root))
    }
}
