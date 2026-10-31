//! What Clawd's card and menu show for each session that waits on the owner: its name, the
//! project that owns it, and its host when another host runs it. Never the question itself.

use mimux_models::HostSession;

use crate::server_link::{projects::ProjectCatalog, sessions::WaitingSession};

/// Longer names and projects end in an ellipsis, so a row stays a glance wide.
const NAME_SHOWN_CHARACTERS_MAX: usize = 22;
const PROJECT_SHOWN_CHARACTERS_MAX: usize = 22;

/// One waiting session as a row: choosing it opens `session` in mimux-gui.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WaitingRow {
    pub(super) session: HostSession,
    pub(super) name: String,
    /// The project that owns the session; none outside every project.
    pub(super) project: Option<String>,
    /// The host that runs another host's session.
    pub(super) host: Option<String>,
}

/// A row per waiting session, in the order `waiting` lists them.
pub(super) fn waiting_rows(
    waiting: &[WaitingSession],
    projects: &ProjectCatalog,
) -> Vec<WaitingRow> {
    waiting
        .iter()
        .map(|waiting| {
            let session = &waiting.session;
            WaitingRow {
                name: elided(session.name().as_ref(), NAME_SHOWN_CHARACTERS_MAX),
                project: projects
                    .project_name(session.name())
                    .map(|name| elided(name.as_ref(), PROJECT_SHOWN_CHARACTERS_MAX)),
                host: session.host().map(ToString::to_string),
                session: session.clone(),
            }
        })
        .collect()
}

fn elided(text: &str, characters_max: usize) -> String {
    if text.chars().count() <= characters_max {
        return text.to_owned();
    }
    let mut shown: String = text.chars().take(characters_max - 1).collect();
    shown.push('…');
    shown
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{ProjectStatus, RemoteHost, SessionName, agents::AgentTime};

    use super::*;
    use crate::server_link::projects::tests::project;

    fn waiting(host: Option<&str>, name: &str) -> WaitingSession {
        let name = SessionName::try_new(name.to_owned()).unwrap();
        WaitingSession {
            session: match host {
                Some(host) => {
                    HostSession::remote(RemoteHost::try_new(host.to_owned()).unwrap(), name)
                }
                None => HostSession::local(name),
            },
            waiting_since: AgentTime::from_unix_micros(0),
        }
    }

    fn shown(row: &WaitingRow) -> (&str, Option<&str>, Option<&str>) {
        (
            row.name.as_str(),
            row.project.as_deref(),
            row.host.as_deref(),
        )
    }

    #[test]
    fn rows_name_each_session_its_project_and_another_hosts_host_in_order() {
        let projects = ProjectCatalog::new([
            project("ORC", "Orchard", "orchard", ProjectStatus::Active),
            project("GH", "Greenhouse lab", "garden", ProjectStatus::Active),
        ]);
        let waiting = [
            waiting(None, "orchard-2"),
            waiting(Some("gus"), "garden"),
            waiting(None, "scratch"),
        ];

        let rows = waiting_rows(&waiting, &projects);

        assert_eq!(
            rows.iter().map(shown).collect::<Vec<_>>(),
            [
                ("orchard-2", Some("Orchard"), None),
                ("garden", Some("Greenhouse lab"), Some("gus")),
                ("scratch", None, None),
            ]
        );
        assert_eq!(
            rows.iter().map(|row| row.session.key()).collect::<Vec<_>>(),
            ["orchard-2", "gus:garden", "scratch"],
            "each row opens its own session"
        );
    }

    #[test]
    fn long_names_and_projects_end_in_an_ellipsis() {
        let projects = ProjectCatalog::new([project(
            "LONG",
            "A greenhouse with a very long name",
            "a-session-with-a-very-long-name",
            ProjectStatus::Active,
        )]);

        let rows = waiting_rows(
            &[waiting(None, "a-session-with-a-very-long-name")],
            &projects,
        );

        assert_eq!(
            shown(&rows[0]),
            (
                "a-session-with-a-very…",
                Some("A greenhouse with a v…"),
                None
            )
        );
        assert_eq!(rows[0].name.chars().count(), NAME_SHOWN_CHARACTERS_MAX);
    }
}
