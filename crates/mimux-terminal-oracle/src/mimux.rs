//! Mimux's development terminal window on the private display, the benchmarks' Mimux side.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context as _, Result};
use mimux_terminal_engine::GridSize;

use crate::{
    bench::{TerminalFeature, TerminalLauncher},
    window::run,
};

/// A `mimux-gui` executable whose version the oracle read.
#[derive(Clone, Debug)]
pub struct MimuxBinary {
    path: PathBuf,
    version: String,
}

impl MimuxBinary {
    /// Reads the version `path` reports, which also checks that it runs.
    pub fn verify(path: PathBuf) -> Result<Self> {
        let output = run(Command::new(&path).arg("--version"))?;
        let text = String::from_utf8_lossy(&output.stdout);
        let version = text
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("mimux-gui "))
            .with_context(|| format!("{} does not report a mimux-gui version", path.display()))?
            .to_owned();
        Ok(Self { path, version })
    }
}

impl TerminalLauncher for MimuxBinary {
    fn name(&self) -> String {
        format!("Mimux {}", self.version)
    }

    /// `mimux-gui dev-terminal`, which reads only the appearance file and runs the script on a
    /// local pseudo-terminal without a server.
    fn command(
        &self,
        _directory: &Path,
        grid: GridSize,
        appearance: &Path,
        script: &Path,
    ) -> Result<Command> {
        let mut command = Command::new(&self.path);
        command
            .arg("dev-terminal")
            .arg("--config")
            .arg(appearance)
            .arg("--columns")
            .arg(grid.columns().to_string())
            .arg("--rows")
            .arg(grid.rows().to_string())
            .arg("--")
            .arg(script);
        Ok(command)
    }

    fn unsupported(&self, feature: TerminalFeature) -> Option<&'static str> {
        match feature {
            TerminalFeature::KeyboardInput | TerminalFeature::CustomShaders => None,
        }
    }
}
