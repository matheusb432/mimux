//! The header's profile selector, after the MUX-0303 detailed list pick: each profile with its
//! projects' colors and its project and open tab counts, marking the one in use.

use std::collections::HashMap;

use mimux_models::{
    ProfileId, ProjectColor, ProjectId, profiles::appearance::ProfileAppearance,
    terminal_catalog::TerminalCatalog,
};

use super::{RequestedProfile, ShellEvent, WindowShell};

/// Bounds the color dots a row draws; its detail still counts every project.
const PROJECT_COLORS_SHOWN_MAX: usize = 12;

/// What the selector reads when it opens, beyond the catalog.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProfileSummaries {
    /// Every project's color, including paused projects outside the selected profile, which the
    /// catalog does not list.
    pub project_colors: HashMap<ProjectId, ProjectColor>,
    /// Each profile's saved tabs.
    pub tab_counts: HashMap<ProfileId, usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileSelectorRow {
    pub profile_id: ProfileId,
    pub name: String,
    pub appearance: ProfileAppearance,
    /// The members' colors in profile order, leaving out members whose color is unknown.
    pub project_colors: Vec<ProjectColor>,
    /// Such as `4 projects · 9 open tabs`; the tab count is left out until known.
    pub detail: String,
    pub in_use: bool,
}

/// Lists every profile in the catalog's order. The profile in use counts the window's own tabs,
/// `in_use_tabs`, which follow it live; others count the tabs `summaries` read.
#[must_use]
pub fn profile_selector_rows(
    catalog: &TerminalCatalog,
    in_use: Option<ProfileId>,
    in_use_tabs: usize,
    summaries: &ProfileSummaries,
) -> Vec<ProfileSelectorRow> {
    let catalog_colors: HashMap<&ProjectId, ProjectColor> = catalog
        .sessions
        .iter()
        .map(|session| (&session.project, session.appearance.color()))
        .collect();
    catalog
        .profiles
        .iter()
        .map(|profile| {
            let id = profile.id();
            let in_use = Some(id) == in_use;
            let project_colors = profile
                .projects()
                .iter()
                .filter_map(|member| {
                    summaries
                        .project_colors
                        .get(member.id())
                        .or_else(|| catalog_colors.get(member.id()))
                        .copied()
                })
                .take(PROJECT_COLORS_SHOWN_MAX)
                .collect();
            let projects = count_label(profile.projects().len(), "project");
            let tabs = if in_use {
                Some(in_use_tabs)
            } else {
                summaries.tab_counts.get(&id).copied()
            };
            ProfileSelectorRow {
                profile_id: id,
                name: profile.name().to_string(),
                appearance: profile.appearance(),
                project_colors,
                detail: match tabs {
                    Some(tabs) => format!("{projects} · {}", count_label(tabs, "open tab")),
                    None => projects,
                },
                in_use,
            }
        })
        .collect()
}

/// Such as `1 project` or `3 projects`.
pub(crate) fn count_label(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

impl WindowShell {
    /// Asks the desktop for what the profile selector lists beyond the catalog.
    pub fn summarize_profiles(&self) {
        self.send(ShellEvent::SummarizeProfiles);
    }

    /// The profile selector's rows, in the catalog's order.
    #[must_use]
    pub fn profile_selector(&self) -> Vec<ProfileSelectorRow> {
        self.catalog.as_ref().map_or_else(Vec::new, |catalog| {
            profile_selector_rows(
                catalog,
                self.status.profile_id,
                self.tabs.sessions().len(),
                &self.profile_summaries,
            )
        })
    }

    pub fn select_profile(&self, profile: RequestedProfile) {
        self.send(ShellEvent::SelectProfile(profile));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

    use mimux_models::{
        Profile, ProfileFileFilter, ProfileName, ProjectAppearance, ProjectIcon, ProjectName,
        terminal_catalog::TerminalCatalogSession,
    };

    use super::*;
    use crate::test_fixtures::{local, project_id};

    fn profile(id: i64, name: &str, projects: &[&str]) -> Profile {
        Profile::try_new(
            ProfileId::try_new(id).unwrap(),
            ProfileName::try_new(name.to_owned()).unwrap(),
            projects.iter().map(|project| project_id(project)),
            ProfileFileFilter::ProfileProjects,
            ProfileAppearance::try_new("code", "#ef72a8").unwrap(),
        )
        .unwrap()
    }

    fn session(project: &str, color: ProjectColor) -> TerminalCatalogSession {
        TerminalCatalogSession {
            project: project_id(project),
            project_name: ProjectName::try_new(project.to_owned()).unwrap(),
            session: local(&project.to_lowercase()),
            appearance: ProjectAppearance::with_inherited_color(ProjectIcon::default(), color),
            live: true,
            in_profile: true,
            host_offer: false,
        }
    }

    const TEAL: ProjectColor = ProjectColor::from_rgb(0x4f, 0xc1, 0xb0);
    const VIOLET: ProjectColor = ProjectColor::from_rgb(0xa2, 0x8d, 0xf6);
    const CORAL: ProjectColor = ProjectColor::from_rgb(0xe0, 0x7a, 0x5f);

    fn catalog() -> TerminalCatalog {
        TerminalCatalog {
            profiles: vec![
                profile(1, "fun", &["ORB"]),
                profile(2, "work", &["ATL", "HAR"]),
                profile(3, "verify", &["FRN"]),
            ],
            sessions: vec![session("ATL", TEAL), session("HAR", VIOLET)],
            remote_hosts: Vec::new(),
        }
    }

    fn work() -> ProfileId {
        ProfileId::try_new(2).unwrap()
    }

    #[test]
    fn rows_mark_the_profile_in_use_and_count_its_window_tabs() {
        let rows = profile_selector_rows(&catalog(), Some(work()), 9, &ProfileSummaries::default());
        let names: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["fun", "work", "verify"]);
        let in_use: Vec<_> = rows.iter().map(|row| row.in_use).collect();
        assert_eq!(in_use, [false, true, false]);
        assert_eq!(rows[1].detail, "2 projects · 9 open tabs");
        assert_eq!(rows[1].project_colors, [TEAL, VIOLET]);
        assert_eq!(
            rows[1].appearance,
            ProfileAppearance::try_new("code", "#ef72a8").unwrap()
        );
    }

    #[test]
    fn other_profiles_count_tabs_once_summaries_arrive() {
        let before =
            profile_selector_rows(&catalog(), Some(work()), 9, &ProfileSummaries::default());
        assert_eq!(before[0].detail, "1 project");
        assert_eq!(before[2].project_colors, []);

        let summaries = ProfileSummaries {
            project_colors: HashMap::from([(project_id("FRN"), CORAL)]),
            tab_counts: HashMap::from([
                (ProfileId::try_new(1).unwrap(), 3),
                (ProfileId::try_new(2).unwrap(), 4),
                (ProfileId::try_new(3).unwrap(), 1),
            ]),
        };
        let after = profile_selector_rows(&catalog(), Some(work()), 9, &summaries);
        assert_eq!(after[0].detail, "1 project · 3 open tabs");
        assert_eq!(after[1].detail, "2 projects · 9 open tabs");
        assert_eq!(after[2].detail, "1 project · 1 open tab");
        assert_eq!(after[2].project_colors, [CORAL]);
    }
}
