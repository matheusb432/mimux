use anyhow::Context as _;
use gtl_models::{
    diffs::{CommitId, CommitIdAbbreviation},
    git::{GitObjectId, TagName},
    tags::{Tag, TagState},
    timestamps::MachineTimestamp,
};
use gtl_wire::v1;

use crate::{cli::TagCommand, server_client::ServerClient};

pub mod bump;

#[must_use]
pub fn run(command: Option<TagCommand>, commits: bool, state: bool) -> crate::ExitCode {
    match TagInvocation::try_from_command(command) {
        Ok(TagInvocation::Bump(args)) => bump::run(args),
        Ok(TagInvocation::Request(request)) => run_request(request, commits, state),
        Err(error) => {
            eprintln!("tag: {error}");
            crate::ExitCode::Usage
        }
    }
}

fn run_request(request: TagRequest, commits: bool, state: bool) -> crate::ExitCode {
    let repo_path = match super::canonical_working_directory() {
        Ok(path) => path,
        Err(error) => return crate::failure::fail("tag", &error),
    };
    let client = match ServerClient::connect() {
        Ok(client) => client,
        Err(error) => return crate::failure::fail("tag", &error),
    };
    let repository_path = repo_path.to_string_lossy().into_owned();
    match request {
        TagRequest::List => finish_tag_list(
            client.list_tags(v1::ListTagsRequest {
                repository_path,
                include_state: state,
            }),
            commits,
        ),
        TagRequest::Add { tag, message } => finish_tag_action(client.add_tag(v1::AddTagRequest {
            repository_path,
            tag: tag.to_string(),
            message,
        })),
        TagRequest::PushAll => {
            finish_tag_action(client.push_tags(v1::PushTagsRequest { repository_path }))
        }
        TagRequest::AddAndPush {
            tag,
            message,
            label,
        } => finish_tag_action(client.add_and_push_tag(v1::AddAndPushTagRequest {
            repository_path,
            tag: tag.to_string(),
            message,
            label: label.map(|label| label.to_string()),
        })),
        TagRequest::Label { tag, label } => {
            finish_tag_action(client.label_tag(v1::LabelTagRequest {
                repository_path,
                tag: tag.to_string(),
                label: label.to_string(),
            }))
        }
    }
}

/// A `gtl tag` invocation whose arguments are checked before the git module is reached.
enum TagInvocation {
    Bump(bump::BumpArgs),
    Request(TagRequest),
}

enum TagRequest {
    List,
    Add {
        tag: TagName,
        message: String,
    },
    PushAll,
    AddAndPush {
        tag: TagName,
        message: String,
        label: Option<TagName>,
    },
    Label {
        tag: TagName,
        label: TagName,
    },
}

#[derive(Debug, thiserror::Error)]
enum TagUsageError {
    #[error("invalid tag name: {0}")]
    InvalidName(#[from] gtl_models::git::TagNameError),
    #[error("tag push --label requires a <tag> to label")]
    LabelWithoutTag,
    #[error("tag push requires both <tag> and <message> when creating a tag")]
    MessageWithoutTag,
}

impl TagInvocation {
    fn try_from_command(command: Option<TagCommand>) -> Result<Self, TagUsageError> {
        let request = match command {
            Some(TagCommand::Ls) | None => TagRequest::List,
            Some(TagCommand::Add { tag, message }) => TagRequest::Add {
                tag: TagName::try_new(tag)?,
                message,
            },
            Some(TagCommand::Push {
                tag: Some(tag),
                message: Some(message),
                label,
            }) => TagRequest::AddAndPush {
                tag: TagName::try_new(tag)?,
                message,
                label: label.map(TagName::try_new).transpose()?,
            },
            Some(TagCommand::Push {
                tag: Some(tag),
                message: None,
                label: Some(label),
            }) => TagRequest::Label {
                tag: TagName::try_new(tag)?,
                label: TagName::try_new(label)?,
            },
            Some(TagCommand::Push {
                tag: None,
                message: None,
                label: None,
            }) => TagRequest::PushAll,
            Some(TagCommand::Push {
                tag: None,
                label: Some(_),
                ..
            }) => return Err(TagUsageError::LabelWithoutTag),
            Some(TagCommand::Push { .. }) => return Err(TagUsageError::MessageWithoutTag),
            Some(TagCommand::Bump {
                message,
                level,
                pattern,
                push,
                dry,
                yes,
            }) => {
                return Ok(Self::Bump(bump::BumpArgs {
                    message,
                    level,
                    pattern,
                    push,
                    dry,
                    yes,
                }));
            }
        };
        Ok(Self::Request(request))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagGroup {
    Single(Tag),
    Canonical { canonical: Tag, labels: Vec<Tag> },
    MoreThanOneTagHasMessage(Vec<Tag>),
    AllLabels(Vec<Tag>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListTagsOk {
    Listed { groups: Vec<TagGroup> },
    Failed { detail: String },
}

#[must_use]
pub fn render_list(list: &ListTagsOk, commits: bool) -> String {
    let groups = match list {
        ListTagsOk::Listed { groups } => groups,
        ListTagsOk::Failed { detail } => return detail.clone(),
    };

    groups
        .iter()
        .flat_map(|group| render_group(group, commits))
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_group(group: &TagGroup, commits: bool) -> Vec<String> {
    match group {
        TagGroup::Single(tag) => vec![render_tag(tag, commits)],
        TagGroup::Canonical { canonical, labels } => {
            let mut lines = vec![render_tag(canonical, commits)];
            lines.extend(labels.iter().map(render_label));
            lines
        }
        TagGroup::MoreThanOneTagHasMessage(tags) | TagGroup::AllLabels(tags) => {
            let Some(first) = tags.first() else {
                return Vec::new();
            };
            let mut lines = vec![abbreviated_commit(first)];
            lines.extend(tags.iter().map(render_label));
            lines
        }
    }
}

fn render_tag(tag: &Tag, commits: bool) -> String {
    let state = render_state(tag.state());
    let message = render_message(tag);
    if commits {
        format!("{} {}{state}{message}", abbreviated_commit(tag), tag.name())
    } else {
        format!("{}{state}{message}", tag.name())
    }
}

fn abbreviated_commit(tag: &Tag) -> String {
    tag.commit()
        .abbreviated(CommitIdAbbreviation::SevenCharacters)
}

fn render_label(tag: &Tag) -> String {
    format!(
        "  - {}{}{}",
        tag.name(),
        render_state(tag.state()),
        render_message(tag)
    )
}

fn render_state(state: Option<TagState>) -> &'static str {
    match state {
        None => "",
        Some(TagState::Local) => " [local]",
        Some(TagState::Remote) => " [remote]",
    }
}

fn render_message(tag: &Tag) -> String {
    tag.message()
        .map_or_else(String::new, |message| format!("  {message}"))
}

fn finish_tag_list(result: anyhow::Result<v1::ListTagsResponse>, commits: bool) -> crate::ExitCode {
    match result {
        Ok(response) => match list_from_grpc(response) {
            Ok(list @ ListTagsOk::Listed { .. }) => {
                let detail = render_list(&list, commits);
                if !detail.is_empty() {
                    println!("{detail}");
                }
                crate::ExitCode::Ok
            }
            Ok(ListTagsOk::Failed { detail }) => {
                eprintln!("tag: {detail}");
                crate::ExitCode::Failed
            }
            Err(error) => crate::failure::fail("tag", &error),
        },
        Err(error) => crate::failure::fail("tag", &error),
    }
}

fn list_from_grpc(response: v1::ListTagsResponse) -> anyhow::Result<ListTagsOk> {
    match response
        .outcome
        .context("the git module omitted the tag-list outcome")?
    {
        v1::list_tags_response::Outcome::Failed(failed) => Ok(ListTagsOk::Failed {
            detail: failed.detail,
        }),
        v1::list_tags_response::Outcome::Listed(listed) => Ok(ListTagsOk::Listed {
            groups: listed
                .groups
                .into_iter()
                .map(tag_group_from_grpc)
                .collect::<anyhow::Result<Vec<_>>>()?,
        }),
    }
}

fn tag_group_from_grpc(group: v1::TagGroup) -> anyhow::Result<TagGroup> {
    match group
        .kind
        .context("the git module omitted the tag-group kind")?
    {
        v1::tag_group::Kind::Single(tag) => Ok(TagGroup::Single(tag_from_grpc(tag)?)),
        v1::tag_group::Kind::Canonical(group) => Ok(TagGroup::Canonical {
            canonical: tag_from_grpc(
                group
                    .canonical
                    .context("the git module omitted the canonical tag")?,
            )?,
            labels: group
                .labels
                .into_iter()
                .map(tag_from_grpc)
                .collect::<anyhow::Result<Vec<_>>>()?,
        }),
        v1::tag_group::Kind::MultipleAnnotated(tags) => Ok(TagGroup::MoreThanOneTagHasMessage(
            tags.tags
                .into_iter()
                .map(tag_from_grpc)
                .collect::<anyhow::Result<Vec<_>>>()?,
        )),
        v1::tag_group::Kind::AllLabels(tags) => Ok(TagGroup::AllLabels(
            tags.tags
                .into_iter()
                .map(tag_from_grpc)
                .collect::<anyhow::Result<Vec<_>>>()?,
        )),
    }
}

fn tag_from_grpc(tag: v1::Tag) -> anyhow::Result<Tag> {
    let state = v1::TagState::try_from(tag.state)
        .context("the git module returned an invalid tag state")?;
    let name = TagName::try_new(tag.name).context("the git module returned an empty tag name")?;
    let commit = CommitId::try_from(tag.commit_id)
        .context("the git module returned an invalid tag commit ID")?;
    let created_at = tag
        .created_at
        .map(|created_at| created_at.parse::<MachineTimestamp>())
        .transpose()
        .context("the git module returned an invalid tag timestamp")?;
    let mut tag = if tag.annotated {
        Tag::annotated(
            name,
            GitObjectId::try_new(tag.object_id)
                .context("the git module returned an invalid tag object ID")?,
            commit,
            created_at,
            tag.message,
        )
    } else {
        Tag::lightweight(name, commit, created_at)
    };
    match state {
        v1::TagState::NotQueried => {}
        v1::TagState::Local => tag.set_state(TagState::Local),
        v1::TagState::Remote => tag.set_state(TagState::Remote),
        v1::TagState::Unspecified => {
            anyhow::bail!("the git module returned an unspecified tag state")
        }
    }
    Ok(tag)
}

struct TagActionResult {
    status: i32,
    detail: String,
    progress: Option<v1::TagOperationProgress>,
}

fn finish_tag_action<Response>(result: anyhow::Result<Response>) -> crate::ExitCode
where
    Response: Into<TagActionResult>,
{
    match result {
        Ok(outcome) => render_tag_action(&outcome.into()),
        Err(error) => crate::failure::fail("tag", &error),
    }
}

fn render_tag_action(outcome: &TagActionResult) -> crate::ExitCode {
    match v1::TagActionStatus::try_from(outcome.status) {
        Ok(
            v1::TagActionStatus::Created | v1::TagActionStatus::NoOp | v1::TagActionStatus::Pushed,
        ) => {
            if !outcome.detail.is_empty() {
                match action_detail(outcome) {
                    Ok(detail) => println!("{detail}"),
                    Err(error) => {
                        eprintln!("tag: {error}");
                        return crate::ExitCode::Failed;
                    }
                }
            }
            crate::ExitCode::Ok
        }
        Ok(v1::TagActionStatus::Failed | v1::TagActionStatus::Aborted) => {
            eprintln!("tag: {}", outcome.detail);
            if let Some(progress) = &outcome.progress {
                match failure_progress(progress) {
                    Ok(detail) if !detail.is_empty() => eprintln!("{detail}"),
                    Ok(_) => {}
                    Err(error) => eprintln!("tag: {error}"),
                }
            }
            crate::ExitCode::Failed
        }
        Ok(v1::TagActionStatus::Unspecified) | Err(_) => {
            eprintln!("tag: the git module returned an invalid tag action status");
            crate::ExitCode::Failed
        }
    }
}

fn progress_tags(references: &[String]) -> anyhow::Result<String> {
    references
        .iter()
        .map(|reference| {
            let name = reference
                .strip_prefix("refs/tags/")
                .context("server returned a non-tag reference")?;
            TagName::try_new(name.to_string())
                .map(|name| name.to_string())
                .map_err(Into::into)
        })
        .collect::<anyhow::Result<Vec<_>>>()
        .map(|tags| tags.join(", "))
}

fn action_detail(outcome: &TagActionResult) -> anyhow::Result<String> {
    let progress = outcome
        .progress
        .as_ref()
        .context("server omitted tag operation progress")?;
    let created = progress_tags(&progress.created_refs)?;
    let pushed = progress_tags(&progress.pushed_or_attempted_refs)?;
    let noun = if progress.created_refs.len() == 1 {
        "tag"
    } else {
        "tags"
    };
    match v1::TagRemotePushProgress::try_from(progress.remote_push)? {
        v1::TagRemotePushProgress::Completed if !created.is_empty() && created == pushed => {
            Ok(format!("Created {noun} {created} and pushed to origin"))
        }
        v1::TagRemotePushProgress::Completed if !created.is_empty() => Ok(format!(
            "Created {noun} {created}; pushed {pushed} to origin"
        )),
        v1::TagRemotePushProgress::Completed => {
            let noun = if progress.pushed_or_attempted_refs.len() == 1 {
                "tag"
            } else {
                "tags"
            };
            Ok(format!("Pushed {noun} {pushed} to origin"))
        }
        v1::TagRemotePushProgress::NotStarted if !created.is_empty() => {
            Ok(format!("Created {noun} {created}"))
        }
        v1::TagRemotePushProgress::NotStarted => Ok(crate::output::sentence(&outcome.detail)),
        v1::TagRemotePushProgress::Indeterminate | v1::TagRemotePushProgress::Unspecified => {
            anyhow::bail!("server returned an unconfirmed tag push as a success")
        }
    }
}

fn failure_progress(progress: &v1::TagOperationProgress) -> anyhow::Result<String> {
    let mut lines = Vec::new();
    if !progress.created_refs.is_empty() {
        lines.push(format!(
            "  Created locally: {}",
            progress_tags(&progress.created_refs)?
        ));
    }
    match v1::TagRemotePushProgress::try_from(progress.remote_push)? {
        v1::TagRemotePushProgress::Completed => lines.push(format!(
            "  Pushed to origin: {}",
            progress_tags(&progress.pushed_or_attempted_refs)?
        )),
        v1::TagRemotePushProgress::Indeterminate => lines.push(format!(
            "  Push outcome unconfirmed: {}",
            progress_tags(&progress.pushed_or_attempted_refs)?
        )),
        v1::TagRemotePushProgress::NotStarted => {}
        v1::TagRemotePushProgress::Unspecified => anyhow::bail!("server omitted tag push progress"),
    }
    Ok(lines.join("\n"))
}

impl From<v1::AddTagResponse> for TagActionResult {
    fn from(response: v1::AddTagResponse) -> Self {
        Self {
            status: response.status,
            detail: response.detail,
            progress: response.progress,
        }
    }
}

impl From<v1::PushTagsResponse> for TagActionResult {
    fn from(response: v1::PushTagsResponse) -> Self {
        Self {
            status: response.status,
            detail: response.detail,
            progress: response.progress,
        }
    }
}

impl From<v1::AddAndPushTagResponse> for TagActionResult {
    fn from(response: v1::AddAndPushTagResponse) -> Self {
        Self {
            status: response.status,
            detail: response.detail,
            progress: response.progress,
        }
    }
}

impl From<v1::LabelTagResponse> for TagActionResult {
    fn from(response: v1::LabelTagResponse) -> Self {
        Self {
            status: response.status,
            detail: response.detail,
            progress: response.progress,
        }
    }
}

#[cfg(test)]
mod tests {
    use gtl_models::tags::{Tag, TagState};

    use super::{ListTagsOk, TagGroup, TagInvocation, TagRequest, TagUsageError, render_list};
    use crate::{
        cli::TagCommand,
        testing::{commit_id, git_object_id, tag_name},
    };

    fn push(
        tag: Option<&str>,
        message: Option<&str>,
        label: Option<&str>,
    ) -> Result<TagInvocation, TagUsageError> {
        TagInvocation::try_from_command(Some(TagCommand::Push {
            tag: tag.map(str::to_owned),
            message: message.map(str::to_owned),
            label: label.map(str::to_owned),
        }))
    }

    #[test]
    fn tag_push_arguments_select_one_request() {
        assert!(matches!(
            push(None, None, None),
            Ok(TagInvocation::Request(TagRequest::PushAll))
        ));
        assert!(matches!(
            push(Some("v1.0.0"), Some("release"), Some("stable")),
            Ok(TagInvocation::Request(TagRequest::AddAndPush {
                label: Some(_),
                ..
            }))
        ));
        assert!(matches!(
            push(Some("v1.0.0"), None, Some("stable")),
            Ok(TagInvocation::Request(TagRequest::Label { .. }))
        ));
    }

    #[test]
    fn incomplete_or_blank_tag_arguments_are_usage_errors_before_any_request() {
        assert!(matches!(
            push(None, None, Some("stable")),
            Err(TagUsageError::LabelWithoutTag)
        ));
        assert!(matches!(
            push(Some("v1.0.0"), None, None),
            Err(TagUsageError::MessageWithoutTag)
        ));
        assert!(matches!(
            push(Some("v1.0.0"), Some("release"), Some(" ")),
            Err(TagUsageError::InvalidName(_))
        ));
        assert!(matches!(
            TagInvocation::try_from_command(Some(TagCommand::Add {
                tag: String::new(),
                message: "release".into(),
            })),
            Err(TagUsageError::InvalidName(_))
        ));
    }

    fn annotated(name: &str, commit_prefix: &str, message: &str) -> Tag {
        Tag::annotated(
            tag_name(name),
            git_object_id("f"),
            commit_id(commit_prefix),
            Some(gtl_models::timestamps::MachineTimestamp::from_unix_seconds(100).unwrap()),
            Some(message.into()),
        )
    }

    fn lightweight(name: &str, commit_prefix: &str) -> Tag {
        Tag::lightweight(
            tag_name(name),
            commit_id(commit_prefix),
            Some(gtl_models::timestamps::MachineTimestamp::from_unix_seconds(110).unwrap()),
        )
    }

    #[test]
    fn tag_list_rendering_preserves_state_messages_labels_and_commit_columns() {
        let mut remote = annotated("v1.0.0", "abc1234", "release");
        remote.set_state(TagState::Remote);
        let mut canonical = annotated("v1.1.0", "def5678", "next");
        canonical.set_state(TagState::Local);
        let mut label = lightweight("stable", "def5678");
        label.set_state(TagState::Local);
        let list = ListTagsOk::Listed {
            groups: vec![
                TagGroup::Single(remote),
                TagGroup::Canonical {
                    canonical,
                    labels: vec![label],
                },
            ],
        };

        assert_eq!(
            render_list(&list, false),
            "v1.0.0 [remote]  release\nv1.1.0 [local]  next\n  - stable [local]"
        );
        assert_eq!(
            render_list(&list, true),
            "abc1234 v1.0.0 [remote]  release\ndef5678 v1.1.0 [local]  next\n  - stable [local]"
        );
    }

    #[test]
    fn tags_without_a_queried_state_render_no_state_column() {
        let list = ListTagsOk::Listed {
            groups: vec![TagGroup::Canonical {
                canonical: annotated("v1.1.0", "def5678", "next"),
                labels: vec![lightweight("stable", "def5678")],
            }],
        };

        assert_eq!(render_list(&list, false), "v1.1.0  next\n  - stable");
    }
}
