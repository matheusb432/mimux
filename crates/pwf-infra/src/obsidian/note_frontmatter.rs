use std::fmt::Write as _;

use pwf_application::ports::task_vault::TaskBodyWrite;
use pwf_models::task::{
    BlockedBy, EffortTier, PriorityTier, TaskId, TaskStatus, TaskTags, TaskTimestamp, TaskTitle,
};
use pwf_wire::task::StoredBlockedBy;
use serde::Deserialize;
use serde_json::Value;

use super::{FrontmatterView, MarkdownFile, MarkdownFileError};

#[derive(Deserialize)]
struct BlockedByFrontmatter {
    #[serde(default)]
    blocked_by: Value,
}

#[derive(Clone, Copy)]
pub(super) struct NewTaskFields<'a> {
    pub id: &'a TaskId,
    pub title: &'a TaskTitle,
    pub project: &'a str,
    pub body: &'a TaskBodyWrite,
    pub created_at: &'a TaskTimestamp,
    pub blocked_by: Option<&'a BlockedBy>,
    pub effort: Option<EffortTier>,
    pub priority: Option<PriorityTier>,
    pub tags: Option<&'a TaskTags>,
}

pub(super) fn new_task_content(fields: NewTaskFields<'_>) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    let _ = writeln!(out, "id: {}", fields.id);
    let _ = writeln!(out, "status: {}", TaskStatus::Active);
    let _ = writeln!(out, "title: {}", Value::String(fields.title.to_string()));
    let _ = writeln!(
        out,
        "project: {}",
        Value::String(fields.project.to_string())
    );
    let _ = writeln!(out, "created_at: {}", fields.created_at);
    if let Some(blocked_by) = fields.blocked_by {
        let _ = writeln!(
            out,
            "blocked_by: {}",
            blocked_by_frontmatter_value(blocked_by)
        );
    }
    if let Some(effort) = fields.effort {
        let _ = writeln!(out, "effort: {effort}");
    }
    if let Some(priority) = fields.priority {
        let _ = writeln!(out, "priority: {priority}");
    }
    if let Some(tags) = fields.tags {
        let _ = writeln!(out, "tags: {}", tags_frontmatter_value(tags));
    }
    out.push_str("---\n");
    match fields.body {
        TaskBodyWrite::Rendered(body) => {
            out.push('\n');
            out.push_str(body.trim_end());
            out.push('\n');
        }
        TaskBodyWrite::Verbatim(body) => out.push_str(body.as_ref()),
    }
    out
}

pub(super) fn set_status(
    file: &mut MarkdownFile,
    status: TaskStatus,
    completed_at: Option<&TaskTimestamp>,
) -> Result<(), MarkdownFileError> {
    file.set_property_rendered("status", Some(status.as_str()), &[])?;
    let completed_at = completed_at.map(ToString::to_string);
    file.set_property_rendered("completed_at", completed_at.as_deref(), &["status"])?;
    file.remove_property("completed")?;
    Ok(())
}

pub(super) fn activate_status(file: &mut MarkdownFile) -> Result<(), MarkdownFileError> {
    if file.property_text("status")?.is_some() {
        file.set_property_rendered("status", Some("active"), &[])?;
    }
    file.remove_property("completed_at")?;
    file.remove_property("completed")?;
    Ok(())
}

pub(super) fn set_blocked_by(
    file: &mut MarkdownFile,
    value: Option<&BlockedBy>,
) -> Result<(), MarkdownFileError> {
    let rendered = value.map(blocked_by_frontmatter_value);
    file.set_property_rendered(
        "blocked_by",
        rendered.as_deref(),
        &["completed_at", "created_at"],
    )?;
    Ok(())
}

fn blocked_by_frontmatter_value(blocked_by: &BlockedBy) -> String {
    format!(
        "[{}]",
        blocked_by
            .iter()
            .map(|id| format!("\"[[{id}]]\""))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

pub(super) fn parse_blocked_by(frontmatter: Option<&FrontmatterView<'_>>) -> StoredBlockedBy {
    let Some(frontmatter) = frontmatter else {
        return StoredBlockedBy::Absent;
    };
    let raw = match frontmatter.get("blocked_by") {
        Ok(Some(raw)) => raw,
        Ok(None) => return StoredBlockedBy::Absent,
        Err(error) => return malformed_blocked_by("", error.to_string()),
    };
    let frontmatter = match frontmatter.deserialize::<BlockedByFrontmatter>() {
        Ok(frontmatter) => frontmatter,
        Err(error) => return malformed_blocked_by(raw, error.to_string()),
    };
    let Value::Array(values) = frontmatter.blocked_by else {
        return malformed_blocked_by(raw, "expected a YAML sequence of quoted wikilinks");
    };
    if values.is_empty() {
        return StoredBlockedBy::Absent;
    }

    let mut identifiers = Vec::with_capacity(values.len());
    for value in values {
        let Value::String(value) = value else {
            return malformed_blocked_by(
                raw,
                "expected every blocked_by entry to be a quoted wikilink",
            );
        };
        let Some(identifier) = value
            .strip_prefix("[[")
            .and_then(|value| value.strip_suffix("]]"))
        else {
            return malformed_blocked_by(
                raw,
                "expected every blocked_by entry to be an Obsidian wikilink",
            );
        };
        let Ok(identifier) = identifier.parse::<TaskId>() else {
            return malformed_blocked_by(raw, "blocked_by contains an invalid task ID");
        };
        identifiers.push(identifier);
    }

    match BlockedBy::try_new(identifiers) {
        Ok(blocked_by) => StoredBlockedBy::Valid(blocked_by),
        Err(_) => StoredBlockedBy::Absent,
    }
}

fn malformed_blocked_by(raw: &str, reason: impl Into<String>) -> StoredBlockedBy {
    StoredBlockedBy::Malformed {
        raw: raw.to_owned(),
        reason: reason.into(),
    }
}

pub(super) fn set_completed_at(
    file: &mut MarkdownFile,
    value: Option<&TaskTimestamp>,
) -> Result<(), MarkdownFileError> {
    let rendered = value.map(ToString::to_string);
    file.set_property_rendered("completed_at", rendered.as_deref(), &["created_at"])?;
    file.remove_property("completed")?;
    Ok(())
}

pub(super) fn set_commits(
    file: &mut MarkdownFile,
    value: Option<&str>,
) -> Result<(), MarkdownFileError> {
    match value {
        Some(value) => {
            file.set_property_after("commits", value, &["completed_at", "created_at"])?;
        }
        None => {
            file.remove_property("commits")?;
        }
    }
    Ok(())
}

pub(super) fn set_effort(
    file: &mut MarkdownFile,
    value: Option<EffortTier>,
) -> Result<(), MarkdownFileError> {
    let rendered = value.map(|value| value.to_string());
    file.set_property_rendered(
        "effort",
        rendered.as_deref(),
        &["completed_at", "created_at"],
    )?;
    Ok(())
}

pub(super) fn set_priority(
    file: &mut MarkdownFile,
    value: Option<PriorityTier>,
) -> Result<(), MarkdownFileError> {
    let rendered = value.map(|value| value.to_string());
    file.set_property_rendered(
        "priority",
        rendered.as_deref(),
        &["effort", "completed_at", "created_at"],
    )?;
    Ok(())
}

pub(super) fn set_tags(
    file: &mut MarkdownFile,
    value: Option<&TaskTags>,
) -> Result<(), MarkdownFileError> {
    let rendered = value.map(tags_frontmatter_value);
    file.set_property_rendered(
        "tags",
        rendered.as_deref(),
        &["priority", "effort", "completed_at", "created_at"],
    )?;
    Ok(())
}

fn tags_frontmatter_value(tags: &TaskTags) -> String {
    format!(
        "[{}]",
        tags.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use pwf_models::task::{BlockedBy, TaskId, TaskStatus, TaskTimestamp, TaskTitle};
    use pwf_wire::task::StoredBlockedBy;

    use super::{
        NewTaskFields, activate_status, new_task_content, parse_blocked_by, set_blocked_by,
        set_status,
    };
    use crate::obsidian::MarkdownFile;

    fn blocked_by(ids: &[&str]) -> BlockedBy {
        BlockedBy::try_new(ids.iter().map(|id| id.parse().unwrap()).collect::<Vec<_>>()).unwrap()
    }

    fn file(source: &str) -> MarkdownFile {
        MarkdownFile::from_source(Path::new("task.md").to_path_buf(), source.to_string())
    }

    fn parsed_blocked_by(file: &MarkdownFile) -> StoredBlockedBy {
        parse_blocked_by(file.frontmatter_view().unwrap().as_ref())
    }

    fn valid_blocked_by(file: &MarkdownFile) -> BlockedBy {
        let blocked_by = match parsed_blocked_by(file) {
            StoredBlockedBy::Valid(blocked_by) => Some(blocked_by),
            StoredBlockedBy::Absent | StoredBlockedBy::Malformed { .. } => None,
        };
        assert!(blocked_by.is_some());
        blocked_by.unwrap()
    }

    fn malformed_blocked_by(file: &MarkdownFile) -> (String, String) {
        let malformed = match parsed_blocked_by(file) {
            StoredBlockedBy::Malformed { raw, reason } => Some((raw, reason)),
            StoredBlockedBy::Absent | StoredBlockedBy::Valid(_) => None,
        };
        assert!(malformed.is_some());
        malformed.unwrap()
    }

    #[test]
    fn new_task_renders_blocked_by_as_a_quoted_wikilink_array() {
        let id = TaskId::try_new("FOO-0003").unwrap();
        let title = TaskTitle::try_new("follow up").unwrap();
        let created_at = "2026-08-20T12:34:56Z".parse::<TaskTimestamp>().unwrap();
        let blockers = blocked_by(&["foo1", "AUX-0014"]);

        let note = new_task_content(NewTaskFields {
            id: &id,
            title: &title,
            project: "foo",
            body: &pwf_application::ports::task_vault::TaskBodyWrite::Rendered("body".into()),
            created_at: &created_at,
            blocked_by: Some(&blockers),
            effort: None,
            priority: None,
            tags: None,
        });

        assert!(
            note.contains("blocked_by: [\"[[FOO-0001]]\", \"[[AUX-0014]]\"]\n"),
            "{note}"
        );
    }

    #[test]
    fn blocked_by_edit_replaces_an_existing_block_sequence_without_touching_other_bytes() {
        let mut file = file(concat!(
            "---\n",
            "id: FOO-0003\n",
            "blocked_by:\n",
            "  - \"[[FOO-0001]]\"\n",
            "  - \"[[FOO-0002]]\"\n",
            "effort: medium\n",
            "---\n\n",
            "body\n",
        ));

        set_blocked_by(&mut file, Some(&blocked_by(&["AUX-0014"]))).unwrap();

        assert_eq!(
            file.source(),
            concat!(
                "---\n",
                "id: FOO-0003\n",
                "blocked_by: [\"[[AUX-0014]]\"]\n",
                "effort: medium\n",
                "---\n\n",
                "body\n",
            )
        );
    }

    #[test]
    fn blocked_by_parser_accepts_inline_and_block_sequences() {
        for source in [
            "---\nblocked_by: [\"[[FOO-0001]]\", \"[[AUX-0014]]\"]\n---\n",
            "---\nblocked_by:\n  - \"[[FOO-0001]]\"\n  - \"[[AUX-0014]]\"\n---\n",
        ] {
            let file = file(source);
            let blocked_by = valid_blocked_by(&file);

            assert_eq!(
                blocked_by.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
                ["FOO-0001", "AUX-0014"]
            );
        }
    }

    #[test]
    fn blocked_by_parser_preserves_a_malformed_scalar_for_boundary_specific_diagnostics() {
        let file = file("---\nblocked_by: \"[[FOO-0001]]\"\n---\n");

        let (raw, reason) = malformed_blocked_by(&file);

        assert_eq!(raw, "\"[[FOO-0001]]\"");
        assert!(reason.contains("sequence"), "{reason}");
    }

    #[test]
    fn close_status_inserts_completion_without_rewriting_other_bytes() {
        let mut file = file(
            "---\nid: FOO-0001\nstatus: active\ncompleted: 2026-07-28\ntitle: task\n---\n\nbody\n",
        );

        set_status(
            &mut file,
            TaskStatus::Done,
            Some(&"2026-07-29T12:34:56Z".parse::<TaskTimestamp>().unwrap()),
        )
        .unwrap();

        assert_eq!(
            file.source(),
            "---\nid: FOO-0001\nstatus: done\ncompleted_at: 2026-07-29T12:34:56+00:00\ntitle: task\n---\n\nbody\n"
        );
    }

    #[test]
    fn activate_removes_every_completion_property() {
        let mut file = file(
            "---\nid: FOO-0001\nstatus: done\ncompleted: 2026-07-28\ncompleted_at: 2026-07-29T12:34:56Z\ntitle: task\n---\n\nbody\n",
        );

        activate_status(&mut file).unwrap();

        assert_eq!(
            file.source(),
            "---\nid: FOO-0001\nstatus: active\ntitle: task\n---\n\nbody\n"
        );
    }

    #[test]
    fn backlog_inserts_status_into_a_legacy_active_note_without_changing_its_body() {
        let mut file = file("---\nid: FOO-0001\ntitle: task\n---\n\nbody\n");
        set_status(&mut file, TaskStatus::Backlog, None).unwrap();
        assert_eq!(file.property_text("status").unwrap(), Some("backlog"));
        assert!(file.source().ends_with("---\n\nbody\n"));
        assert_eq!(file.property_text("completed_at").unwrap(), None);
    }
}
