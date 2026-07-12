//! Open-terminal policy: what tapping a tab means. Pure decisions only —
//! gathering inputs and spawning live in the slice handler and the adapter.

use std::path::PathBuf;

use domain::{
    repos::{Repo, session_name_for},
    terminal::SessionName,
};

/// The full vocabulary of a terminal open. No multiplexer or shell names here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalPlan {
    AttachSession(SessionName),
    OpenShell { cwd: PathBuf },
}

/// The reattach rule: an explicit cwd always opens a shell there; a live
/// session reattaches; otherwise a shell opens in the tab's repo, else home.
/// Never creates or resurrects a session — EXITED names must not be in `live`.
#[must_use]
pub fn resolve_plan(
    name: &SessionName,
    requested_cwd: Option<PathBuf>,
    live: &[String],
    repo_dir: Option<PathBuf>,
    home: PathBuf,
) -> TerminalPlan {
    if let Some(cwd) = requested_cwd {
        return TerminalPlan::OpenShell { cwd };
    }
    if live.iter().any(|s| s == name.as_ref()) {
        return TerminalPlan::AttachSession(name.clone());
    }
    TerminalPlan::OpenShell {
        cwd: repo_dir.unwrap_or(home),
    }
}

/// Reverse of the repo→session naming rule: the repo whose derived session
/// name equals `name`, if any.
#[must_use]
pub fn repo_dir_for(name: &SessionName, repos: &[Repo]) -> Option<PathBuf> {
    repos
        .iter()
        .find(|repo| session_name_for(repo).as_ref() == name.as_ref())
        .map(|repo| PathBuf::from(&repo.path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(s: &str) -> SessionName {
        SessionName::try_new(s.to_string()).unwrap()
    }

    #[test]
    fn requested_cwd_always_opens_a_shell_there() {
        let plan = resolve_plan(
            &name("cfg"),
            Some(PathBuf::from("/repo/loom")),
            &["cfg".into()], // even though the session is live
            Some(PathBuf::from("/repo/loom")),
            PathBuf::from("/home/u"),
        );
        assert_eq!(
            plan,
            TerminalPlan::OpenShell {
                cwd: PathBuf::from("/repo/loom")
            }
        );
    }

    #[test]
    fn live_session_reattaches() {
        let plan = resolve_plan(
            &name("cfg"),
            None,
            &["crm".into(), "cfg".into()],
            Some(PathBuf::from("/repo/loom")),
            PathBuf::from("/home/u"),
        );
        assert_eq!(plan, TerminalPlan::AttachSession(name("cfg")));
    }

    #[test]
    fn dead_session_with_repo_match_opens_shell_in_repo() {
        let plan = resolve_plan(
            &name("cfg"),
            None,
            &["crm".into()],
            Some(PathBuf::from("/repo/loom")),
            PathBuf::from("/home/u"),
        );
        assert_eq!(
            plan,
            TerminalPlan::OpenShell {
                cwd: PathBuf::from("/repo/loom")
            }
        );
    }

    #[test]
    fn unknown_name_opens_shell_at_home() {
        let plan = resolve_plan(&name("scratch"), None, &[], None, PathBuf::from("/home/u"));
        assert_eq!(
            plan,
            TerminalPlan::OpenShell {
                cwd: PathBuf::from("/home/u")
            }
        );
    }

    #[test]
    fn repo_dir_for_maps_by_session_name_rule() {
        let repos = vec![
            Repo {
                path: "/home/u/projects/loom".into(),
                code: Some("CFG".into()),
                slug: "loom".into(),
            },
            Repo {
                path: "/home/u/projects/study-notes".into(),
                code: None,
                slug: "study-notes".into(),
            },
        ];
        assert_eq!(
            repo_dir_for(&name("cfg"), &repos),
            Some(PathBuf::from("/home/u/projects/loom"))
        );
        assert_eq!(
            repo_dir_for(&name("study-notes"), &repos),
            Some(PathBuf::from("/home/u/projects/study-notes"))
        );
        assert_eq!(repo_dir_for(&name("nope"), &repos), None);
    }
}
