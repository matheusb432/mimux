//! The text the git window shows for the git module's values: tab labels, file statuses, commit
//! dates, and errors.

use gtl_client::ViewerClientError;
use gtl_models::{
    diffs::DiffViewTitle,
    recipes::{RecipeLabel, RecipeLabelChanges, RecipeLabelHead},
    timestamps::MachineTimestamp,
};
use gtl_wire::viewer::{ViewerFileStatus, ViewerTab};

/// How a tab names itself: the name the user gave it, else what its recipe compares.
#[must_use]
pub fn tab_label(tab: &ViewerTab) -> String {
    tab.custom_name
        .clone()
        .unwrap_or_else(|| recipe_label(&tab.label))
}

#[must_use]
pub fn recipe_label(label: &RecipeLabel) -> String {
    match label {
        RecipeLabel::Named { name } => name.to_string(),
        RecipeLabel::Repository { repository } => repository.to_string(),
        RecipeLabel::Compared {
            repository,
            base,
            head,
        } => {
            let head = match head {
                RecipeLabelHead::Revision { revision } => revision.to_string(),
                RecipeLabelHead::WorkingTree => "working".to_owned(),
            };
            format!("{repository} | {base}->{head}")
        }
        RecipeLabel::Changes {
            repository,
            changes,
        } => {
            let changes = match changes {
                RecipeLabelChanges::Unpushed => "diff".to_owned(),
                RecipeLabelChanges::UnpushedCommits { count } => {
                    plural(count.into_inner(), "commit", "commits")
                }
                RecipeLabelChanges::WorkingTree { base } => format!("{base}->working"),
                RecipeLabelChanges::Commit { rev } => format!("{rev}^!"),
                RecipeLabelChanges::Range { range } => range.to_string(),
                RecipeLabelChanges::MergeInto { base } => format!("merge ->{base}"),
                RecipeLabelChanges::Merge { branch, upstream } => {
                    format!("merge {branch}->{upstream}")
                }
                RecipeLabelChanges::LastCommits { count } => format!(
                    "last {}",
                    plural(u64::from(count.get()), "commit", "commits")
                ),
            };
            format!("{repository}: {changes}")
        }
    }
}

#[must_use]
pub fn view_title(title: &DiffViewTitle) -> String {
    match title {
        DiffViewTitle::Diff => "diff".to_owned(),
        DiffViewTitle::MergeDiff => "merge-diff".to_owned(),
        DiffViewTitle::Commit { id } => format!("commit {}", short_commit(id.as_ref())),
        DiffViewTitle::Named { name } => name.to_string(),
    }
}

/// The ten leading characters of a commit id, as the viewer shows ids.
#[must_use]
pub fn short_commit(id: &str) -> &str {
    id.get(..10).unwrap_or(id)
}

#[must_use]
pub const fn file_status_letter(status: ViewerFileStatus) -> &'static str {
    match status {
        ViewerFileStatus::Added => "A",
        ViewerFileStatus::Deleted => "D",
        ViewerFileStatus::Renamed => "R",
        ViewerFileStatus::Modified => "M",
    }
}

/// `count` with its noun, such as "1 commit" or "3 commits".
#[must_use]
pub fn plural(count: u64, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// A commit date relative to `now` within a week, else its date and minute in the offset the
/// commit recorded.
#[must_use]
pub fn relative_date(timestamp: &MachineTimestamp, now: jiff::Timestamp) -> String {
    let seconds = now.as_second() - timestamp.instant().as_second();
    match seconds {
        ..60 => "just now".to_owned(),
        60..3_600 => format!(
            "{} ago",
            plural((seconds / 60).unsigned_abs(), "minute", "minutes")
        ),
        3_600..86_400 => format!(
            "{} ago",
            plural((seconds / 3_600).unsigned_abs(), "hour", "hours")
        ),
        86_400..604_800 => format!(
            "{} ago",
            plural((seconds / 86_400).unsigned_abs(), "day", "days")
        ),
        _ => timestamp.display_minute(),
    }
}

/// What the window says about a failed request.
#[must_use]
pub fn error_text(error: &ViewerClientError) -> String {
    match error {
        ViewerClientError::ProtocolMismatch => {
            "This window and mimux-server are different builds. Install matching builds and \
             restart both; `mimux doctor` reports which installed builds differ."
                .to_owned()
        }
        ViewerClientError::Disconnected => "mimux-server's git module is not answering.".to_owned(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use gtl_models::{git::CommitCount, paths::ProjectName};

    use super::*;

    fn name(text: &str) -> ProjectName {
        ProjectName::try_new(text.to_owned()).unwrap()
    }

    #[test]
    fn recipe_labels_name_the_repository_and_what_it_compares() {
        assert_eq!(
            recipe_label(&RecipeLabel::Changes {
                repository: name("mimux"),
                changes: RecipeLabelChanges::UnpushedCommits {
                    count: CommitCount::new(2)
                },
            }),
            "mimux: 2 commits"
        );
        assert_eq!(
            recipe_label(&RecipeLabel::Changes {
                repository: name("mimux"),
                changes: RecipeLabelChanges::Unpushed,
            }),
            "mimux: diff"
        );
        assert_eq!(
            recipe_label(&RecipeLabel::Named {
                name: name("review")
            }),
            "review"
        );
    }

    #[test]
    fn dates_read_relative_within_a_week() {
        let now = jiff::Timestamp::from_second(1_000_000_000).unwrap();
        let at = |seconds_ago: i64| {
            MachineTimestamp::from_unix_seconds(1_000_000_000 - seconds_ago).unwrap()
        };

        assert_eq!(relative_date(&at(5), now), "just now");
        assert_eq!(relative_date(&at(60), now), "1 minute ago");
        assert_eq!(relative_date(&at(7_200), now), "2 hours ago");
        assert_eq!(relative_date(&at(86_400 * 3), now), "3 days ago");
        assert_eq!(relative_date(&at(86_400 * 8), now), "2001-09-01 01:46");
    }
}
