//! The choices `mimux setup` hands to the server that creates the database.

use std::{
    io::{self, Read, Write},
    path::PathBuf,
};

use mimux_models::{ProjectPath, TerminalShellLifecycle};
use serde::{Deserialize, Serialize};

pub const FILE_EXTENSION: &str = "setup.json";

pub struct FirstRun {
    pub lifecycle: TerminalShellLifecycle,
    pub directory: Option<ProjectPath>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Choices {
    lifecycle: String,
    directory: Option<PathBuf>,
}

impl FirstRun {
    pub fn write_to(&self, output: impl Write) -> io::Result<()> {
        let choices = Choices {
            lifecycle: self.lifecycle.as_str().to_owned(),
            directory: self.directory.clone().map(Into::into),
        };
        serde_json::to_writer(output, &choices)?;
        Ok(())
    }

    pub fn read_from(input: impl Read) -> io::Result<Self> {
        let choices: Choices = serde_json::from_reader(input.take(64 * 1024))?;
        Ok(Self {
            lifecycle: TerminalShellLifecycle::try_from(choices.lifecycle.as_str())
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
            directory: choices
                .directory
                .map(ProjectPath::try_new)
                .transpose()
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
        })
    }
}
