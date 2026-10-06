use serde::Serialize;
use serde_json::{Value, json};

use crate::error::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExitCode {
    Success,
    Unexpected,
    InvalidInvocation,
    Inactive,
    Conflict,
    Unavailable,
    NotFound,
}

impl ExitCode {
    pub const fn value(self) -> i32 {
        match self {
            Self::Success => 0,
            Self::Unexpected => 1,
            Self::InvalidInvocation => 2,
            Self::Inactive => 3,
            Self::Conflict => 4,
            Self::Unavailable => 5,
            Self::NotFound => 6,
        }
    }

    /// Recovers the code another `mimux` process exited with; unknown values are unexpected.
    pub fn from_value(value: i32) -> Self {
        [
            Self::Success,
            Self::InvalidInvocation,
            Self::Inactive,
            Self::Conflict,
            Self::Unavailable,
            Self::NotFound,
        ]
        .into_iter()
        .find(|code| code.value() == value)
        .unwrap_or(Self::Unexpected)
    }
}

pub struct Outcome {
    pub code: ExitCode,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    pub(crate) fn mutation(
        action: &str,
        id: impl Serialize + std::fmt::Display,
        json_output: bool,
    ) -> Result<Self, Error> {
        if json_output {
            Self::json(ExitCode::Success, &json!({"id": id}))
        } else {
            Ok(Self::success(format!("{action}: {id}")))
        }
    }

    pub(crate) fn collection(
        records: &[Value],
        json_output: bool,
        summary: impl Fn(&Value) -> String,
    ) -> Result<Self, Error> {
        if json_output {
            Self::json(ExitCode::Success, &records)
        } else {
            let stdout = records.iter().map(summary).collect::<Vec<_>>().join("\n");
            Ok(Self {
                code: ExitCode::Success,
                stdout: if stdout.is_empty() {
                    stdout
                } else {
                    with_newline(stdout)
                },
                stderr: String::new(),
            })
        }
    }
    pub fn success(message: impl Into<String>) -> Self {
        Self::stdout(ExitCode::Success, message)
    }

    pub fn stdout(code: ExitCode, message: impl Into<String>) -> Self {
        Self {
            code,
            stdout: with_newline(message.into()),
            stderr: String::new(),
        }
    }

    pub fn json<T: Serialize>(code: ExitCode, report: &T) -> Result<Self, Error> {
        serde_json::to_string_pretty(report)
            .map(|json| Self::stdout(code, json))
            .map_err(|error| Error::Unexpected(format!("serializing JSON output failed: {error}")))
    }

    pub fn from_error(error: &Error) -> Self {
        Self {
            code: error.exit_code(),
            stdout: String::new(),
            stderr: format!("mimux: {error}\n"),
        }
    }
}

fn with_newline(mut message: String) -> String {
    if !message.ends_with('\n') {
        message.push('\n');
    }
    message
}
