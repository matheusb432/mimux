//! The Ask window's files in its port's `gui/<port>/` directory: each conversation's session, and
//! each conversation's context pointer, what the user viewed when they last summoned it, kept as
//! JSON in `gui/<port>/ask/` for `mimux ask context` to hand Claude Code.

use std::{collections::BTreeMap, path::PathBuf};

use mimux_models::{ProjectId, ProjectName, ProjectPath, RemoteHost, SessionName, host_path};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Bounds a pointer read, far above what one holds.
pub const ASK_CONTEXT_POINTER_BYTES_MAX: u64 = 64 * 1024;

/// The Ask window's conversations' sessions, kept as `ask.json`. Unknown fields are ignored, so an
/// older window still reads what a newer one saved.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedAskSessions {
    /// Each conversation's session name, keyed by the conversation's scratch session name base.
    pub sessions: BTreeMap<String, String>,
}

/// Unknown fields are ignored, so an older reader still reads what a newer window wrote.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "SavedPointer", into = "SavedPointer")]
pub struct AskContextPointer {
    /// The project of the tab in view, absent for the plain conversation.
    pub project: Option<AskContextProject>,
    /// The configured host running the session in view, absent for this machine.
    pub host: Option<RemoteHost>,
    /// The session in view, absent when Ask was summoned away from every session.
    pub viewed_session: Option<SessionName>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AskContextProject {
    pub id: ProjectId,
    pub name: ProjectName,
    pub path: ProjectPath,
}

#[derive(Debug, Error, Eq, PartialEq)]
#[error("the Ask context pointer's {0} is invalid")]
pub struct AskContextPointerError(&'static str);

#[derive(Serialize, Deserialize)]
struct SavedPointer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project: Option<SavedProject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    viewed_session: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct SavedProject {
    id: String,
    name: String,
    path: String,
}

impl TryFrom<SavedPointer> for AskContextPointer {
    type Error = AskContextPointerError;

    fn try_from(saved: SavedPointer) -> Result<Self, Self::Error> {
        let project = saved
            .project
            .map(|project| {
                Ok::<_, AskContextPointerError>(AskContextProject {
                    id: ProjectId::try_new(project.id)
                        .map_err(|_| AskContextPointerError("project ID"))?,
                    name: ProjectName::try_new(project.name)
                        .map_err(|_| AskContextPointerError("project name"))?,
                    path: ProjectPath::try_new(PathBuf::from(project.path))
                        .map_err(|_| AskContextPointerError("project path"))?,
                })
            })
            .transpose()?;
        Ok(Self {
            project,
            host: saved
                .host
                .map(RemoteHost::try_new)
                .transpose()
                .map_err(|_| AskContextPointerError("host"))?,
            viewed_session: saved
                .viewed_session
                .map(SessionName::try_new)
                .transpose()
                .map_err(|_| AskContextPointerError("viewed session"))?,
        })
    }
}

impl From<AskContextPointer> for SavedPointer {
    fn from(pointer: AskContextPointer) -> Self {
        Self {
            project: pointer.project.map(|project| SavedProject {
                id: project.id.into_inner(),
                name: project.name.into_inner(),
                path: host_path::to_text(project.path.as_path()),
            }),
            host: pointer.host.map(|host| host.as_ref().to_owned()),
            viewed_session: pointer.viewed_session.map(SessionName::into_inner),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointers_round_trip_and_reject_invalid_values() {
        let pointer = AskContextPointer {
            project: Some(AskContextProject {
                id: ProjectId::try_new("MUX".to_owned()).unwrap(),
                name: ProjectName::try_new("Mimux".to_owned()).unwrap(),
                path: ProjectPath::try_new(PathBuf::from("/src/mimux")).unwrap(),
            }),
            host: RemoteHost::try_new("gus".to_owned()).ok(),
            viewed_session: SessionName::try_new("mimux-2".to_owned()).ok(),
        };
        let json = serde_json::to_string(&pointer).unwrap();
        assert_eq!(
            json,
            r#"{"project":{"id":"MUX","name":"Mimux","path":"/src/mimux"},"host":"gus","viewed_session":"mimux-2"}"#
        );
        assert_eq!(
            serde_json::from_str::<AskContextPointer>(&json).unwrap(),
            pointer
        );
        assert_eq!(
            serde_json::from_str::<AskContextPointer>(r#"{"later":1}"#).unwrap(),
            AskContextPointer::default()
        );
        assert_eq!(
            serde_json::to_string(&AskContextPointer::default()).unwrap(),
            "{}"
        );
        for invalid in [
            r#"{"project":{"id":"MUX","name":"Mimux","path":"src/mimux"}}"#,
            r#"{"viewed_session":"a b"}"#,
            r#"{"host":"-oProxyCommand"}"#,
        ] {
            assert!(
                serde_json::from_str::<AskContextPointer>(invalid).is_err(),
                "{invalid}"
            );
        }
    }
}
