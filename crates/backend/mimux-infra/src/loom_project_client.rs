//! Async Loom project adapter backed by `loom project list --json`.

use std::{path::PathBuf, process::Stdio, time::Duration};

use mimux_application::ports::{ProjectClient, ProjectClientError};
use mimux_models::{Project, ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName};
use serde::Deserialize;
use tokio::{
    io::AsyncReadExt as _,
    process::{Child, Command},
    time::timeout,
};

const DEFAULT_WAIT_TIMEOUT: Duration = Duration::from_secs(2);
const OUTPUT_BYTES_MAX: usize = 1024 * 1024;

#[derive(Clone, Debug)]
pub struct LoomProjectClient {
    bin: String,
    home: PathBuf,
    wait_timeout: Duration,
}

impl LoomProjectClient {
    #[must_use]
    pub fn new(bin: impl Into<String>, home: impl Into<PathBuf>) -> Self {
        Self {
            bin: bin.into(),
            home: home.into(),
            wait_timeout: DEFAULT_WAIT_TIMEOUT,
        }
    }

    async fn output(&self) -> Result<Vec<u8>, ProjectClientError> {
        let mut child = Command::new(&self.bin)
            .args(["project", "list", "--json"])
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| ProjectClientError::Unavailable {
                message: format!("starting loom: {error}"),
            })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ProjectClientError::Unavailable {
                message: "loom stdout pipe is unavailable".into(),
            })?;
        let mut bytes = Vec::new();
        let process = async {
            let mut bounded_stdout =
                stdout.take(u64::try_from(OUTPUT_BYTES_MAX).unwrap_or(u64::MAX) + 1);
            let read = bounded_stdout.read_to_end(&mut bytes);
            let wait = child.wait();
            let (read, status) = tokio::join!(read, wait);
            (read, status)
        };

        let Ok((read, status)) = timeout(self.wait_timeout, process).await else {
            return Err(ProjectClientError::Unavailable {
                message: stop_child(
                    &mut child,
                    format!(
                        "loom did not return within {}ms",
                        self.wait_timeout.as_millis()
                    ),
                )
                .await,
            });
        };
        read.map_err(|error| ProjectClientError::Unavailable {
            message: format!("reading loom output: {error}"),
        })?;
        if bytes.len() > OUTPUT_BYTES_MAX {
            return Err(ProjectClientError::InvalidData {
                message: format!("loom output exceeds {OUTPUT_BYTES_MAX} bytes"),
            });
        }
        let status = status.map_err(|error| ProjectClientError::Unavailable {
            message: format!("waiting for loom: {error}"),
        })?;
        if !status.success() {
            return Err(ProjectClientError::Unavailable {
                message: format!("loom exited with {status}"),
            });
        }

        Ok(bytes)
    }
}

impl ProjectClient for LoomProjectClient {
    async fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError> {
        let output = self.output().await?;
        parse_projects_json(&output, &self.home)
    }
}

async fn stop_child(child: &mut Child, message: impl Into<String>) -> String {
    let message = message.into();
    let kill = child.kill().await;
    let reap = child.wait().await;

    match (kill, reap) {
        (Ok(()), Ok(_)) => message,
        (kill, reap) => format!("{message}; kill: {kill:?}; reap: {reap:?}"),
    }
}

#[derive(Deserialize)]
struct LoomProject {
    id: Option<String>,
    title: String,
    mux_session_name: String,
    source: LoomProjectSource,
    is_paused: bool,
    color: Option<String>,
}

#[derive(Deserialize)]
struct LoomProjectSource {
    kind: String,
    value: String,
}

fn parse_projects_json(
    raw: &[u8],
    home: &std::path::Path,
) -> Result<Vec<Project>, ProjectClientError> {
    let records = serde_json::from_slice::<Vec<LoomProject>>(raw).map_err(|error| {
        ProjectClientError::InvalidData {
            message: format!("parsing loom project JSON: {error}"),
        }
    })?;
    let mut projects = Vec::with_capacity(records.len());

    for record in records {
        let Some(id) = record.id else {
            continue;
        };
        if record.is_paused || record.source.kind != "directory" {
            continue;
        }

        let id = ProjectId::try_new(id).map_err(|error| ProjectClientError::InvalidData {
            message: format!("invalid loom project ID: {error}"),
        })?;
        let title = ProjectName::try_new(record.title).map_err(|error| {
            ProjectClientError::InvalidData {
                message: format!("invalid loom project title: {error}"),
            }
        })?;
        let mux_session_name =
            ProjectMuxSessionName::try_new(record.mux_session_name).map_err(|error| {
                ProjectClientError::InvalidData {
                    message: format!("invalid loom project mux session name: {error}"),
                }
            })?;
        let color = record
            .color
            .map(ProjectColor::try_new)
            .transpose()
            .map_err(|error| ProjectClientError::InvalidData {
                message: format!("invalid loom project color: {error}"),
            })?
            .unwrap_or_default();
        let path = expand_home(&record.source.value, home);
        let project =
            Project::try_new(id, title, mux_session_name, path, color).map_err(|error| {
                ProjectClientError::InvalidData {
                    message: format!("invalid loom project: {error}"),
                }
            })?;
        projects.push(project);
    }

    Ok(projects)
}

fn expand_home(value: &str, home: &std::path::Path) -> PathBuf {
    if value == "~" {
        return home.to_path_buf();
    }
    value
        .strip_prefix("~/")
        .map_or_else(|| PathBuf::from(&value), |relative| home.join(relative))
}

#[cfg(test)]
mod tests {
    use std::{os::unix::fs::PermissionsExt, path::Path};

    use mimux_application::ports::{ProjectClient, ProjectClientError};

    use super::*;

    const PROJECTS_JSON: &str = r##"[
        {
            "id": "LOM",
            "title": "loom",
            "mux_session_name": "loom-tools",
            "source": {"kind": "directory", "value": "~/projects/loom"},
            "is_paused": false,
            "affiliation": "personal",
            "color": "#EF7C1A",
            "groups": ["rust"]
        },
        {
            "id": "PWF",
            "title": "pwf",
            "mux_session_name": "pending-work",
            "source": {"kind": "directory", "value": "/srv/pwf"},
            "is_paused": false,
            "color": null
        },
        {
            "id": "OLD",
            "title": "old",
            "mux_session_name": "retired-project",
            "source": {"kind": "directory", "value": "/srv/old"},
            "is_paused": true,
            "color": "#123456"
        },
        {
            "id": null,
            "title": "unidentified",
            "mux_session_name": "unidentified",
            "source": {"kind": "directory", "value": "/srv/unidentified"},
            "is_paused": false,
            "color": "#123456"
        },
        {
            "id": "WEB",
            "title": "website",
            "mux_session_name": "website",
            "source": {"kind": "url", "value": "https://example.com"},
            "is_paused": false,
            "color": "#123456"
        }
    ]"##;

    #[test]
    fn parses_supported_active_projects_into_validated_models() {
        let projects = parse_projects_json(PROJECTS_JSON.as_bytes(), Path::new("/home/u"))
            .expect("valid Loom project JSON");

        assert_eq!(projects.len(), 2);
        assert_eq!(projects[0].id().as_ref(), "LOM");
        assert_eq!(projects[0].title().as_ref(), "loom");
        assert_eq!(projects[0].mux_session_name().as_ref(), "loom-tools");
        assert_eq!(projects[0].path(), Path::new("/home/u/projects/loom"));
        assert_eq!(projects[0].color().to_string(), "#ef7c1a");
        assert_eq!(projects[1].id().as_ref(), "PWF");
        assert_eq!(projects[1].mux_session_name().as_ref(), "pending-work");
        assert_eq!(projects[1].color(), ProjectColor::default());
    }

    #[test]
    fn rejects_data_that_does_not_form_mimux_value_types() {
        let invalid = r#"[{
            "id": "TOO-LONG",
            "title": "loom",
            "mux_session_name": "loom-tools",
            "source": {"kind": "directory", "value": "relative/loom"},
            "is_paused": false,
            "color": "orange"
        }]"#;

        let error = parse_projects_json(invalid.as_bytes(), Path::new("/home/u"))
            .expect_err("invalid project data");

        assert!(matches!(error, ProjectClientError::InvalidData { .. }));
    }

    #[tokio::test]
    async fn invokes_the_json_project_list_command() {
        let directory = tempfile::tempdir().expect("tempdir");
        let script = directory.path().join("loom");
        write_executable(
            &script,
            &format!(
                "#!/bin/sh\n[ \"$#\" -eq 3 ] && [ \"$1\" = project ] && [ \"$2\" = list ] && [ \"$3\" = --json ] || exit 64\nprintf '%s' '{PROJECTS_JSON}'\n"
            ),
        );
        let client = LoomProjectClient::new(script.to_string_lossy(), "/home/u");

        let projects = client.list_projects().await.expect("Loom project list");

        assert_eq!(projects.len(), 2);
    }

    #[tokio::test]
    async fn rejects_oversized_output_and_reaps_loom() {
        let directory = tempfile::tempdir().expect("tempdir");
        let marker = directory.path().join("loom.pid");
        let output = directory.path().join("projects.json");
        std::fs::write(&output, "x".repeat(OUTPUT_BYTES_MAX + 1)).expect("write oversized output");
        let script = directory.path().join("loom");
        write_executable(
            &script,
            &format!(
                "#!/bin/sh\nprintf '%s' $$ > '{}'\nexec cat '{}'\n",
                marker.display(),
                output.display()
            ),
        );
        let client = LoomProjectClient::new(script.to_string_lossy(), "/home/u");

        let error = client
            .list_projects()
            .await
            .expect_err("oversized Loom output");

        assert!(matches!(error, ProjectClientError::InvalidData { .. }));
        assert_process_reaped(&marker);
    }

    #[tokio::test]
    async fn timeout_kills_and_reaps_loom() {
        let directory = tempfile::tempdir().expect("tempdir");
        let marker = directory.path().join("loom.pid");
        let script = directory.path().join("loom");
        write_executable(
            &script,
            &format!(
                "#!/bin/sh\nprintf '%s' $$ > '{}'\nexec sleep 30\n",
                marker.display()
            ),
        );
        let client = LoomProjectClient::new(script.to_string_lossy(), "/home/u");
        let result = client.list_projects();
        tokio::pin!(result);
        let marker_ready = async {
            while !marker.exists() {
                tokio::task::yield_now().await;
            }
        };
        tokio::pin!(marker_ready);

        tokio::select! {
            biased;
            () = &mut marker_ready => {}
            early_result = &mut result => {
                panic!("Loom exited before writing its pid marker: {early_result:?}");
            }
            () = tokio::time::sleep(Duration::from_secs(1)) => {
                panic!("Loom did not write its pid marker within 1s");
            }
        }

        let error = tokio::time::timeout(Duration::from_secs(3), &mut result)
            .await
            .expect("Loom client did not enforce its timeout")
            .expect_err("Loom timeout");

        assert!(matches!(error, ProjectClientError::Unavailable { .. }));
        assert_process_reaped(&marker);
    }

    #[tokio::test]
    async fn unsuccessful_process_is_unavailable() {
        let directory = tempfile::tempdir().expect("tempdir");
        let script = directory.path().join("loom");
        write_executable(&script, "#!/bin/sh\nexit 7\n");
        let client = LoomProjectClient::new(script.to_string_lossy(), "/home/u");

        let error = client.list_projects().await.expect_err("unsuccessful Loom");

        assert!(matches!(error, ProjectClientError::Unavailable { .. }));
    }

    fn write_executable(path: &Path, contents: &str) {
        std::fs::write(path, contents).expect("write Loom fixture");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .expect("make Loom fixture executable");
    }

    fn assert_process_reaped(marker: &Path) {
        let pid = std::fs::read_to_string(marker)
            .expect("Loom pid marker")
            .trim()
            .parse::<u32>()
            .expect("Loom pid");
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
    }
}
