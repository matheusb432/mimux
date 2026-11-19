use std::{collections::BTreeMap, fmt::Write as _};

use anyhow::Result;
use gtl_models::{
    projects::catalogue::ProjectId,
    tags::{TagPatternName, TagPatternSet, TagPatternSetError, TagTemplate},
};
use gtl_wire::{proto::project_settings::encode_tag_patterns, v1};
use serde::Serialize;

use crate::{cli::PushAllMembership, server_client::ServerClient};

/// The changes `gtl project settings` asks for; empty prints the settings unchanged.
#[derive(Debug, Default)]
pub struct ProjectSettingsChange {
    excluded_from_push_all: Option<bool>,
    tag_patterns: Option<v1::update_project_settings_request::TagPatternsUpdate>,
}

impl ProjectSettingsChange {
    /// Refuses tag patterns that do not form a set, such as a default no pattern names.
    pub fn from_arguments(
        push_all: Option<PushAllMembership>,
        tag_patterns: Vec<(TagPatternName, TagTemplate)>,
        default_tag_pattern: Option<TagPatternName>,
        clear_tag_patterns: bool,
    ) -> Result<Self, ProjectSettingsChangeError> {
        use v1::update_project_settings_request::TagPatternsUpdate;

        let count = tag_patterns.len();
        let tag_patterns = if clear_tag_patterns {
            Some(TagPatternsUpdate::UseDefaultTagPatterns(true))
        } else if tag_patterns.is_empty() {
            None
        } else {
            let set = TagPatternSet::try_new(tag_patterns, default_tag_pattern)?;
            if set.patterns().len() != count {
                return Err(ProjectSettingsChangeError::RepeatedName);
            }
            Some(TagPatternsUpdate::TagPatterns(encode_tag_patterns(&set)))
        };
        Ok(Self {
            excluded_from_push_all: push_all
                .map(|membership| membership == PushAllMembership::Exclude),
            tag_patterns,
        })
    }

    const fn is_empty(&self) -> bool {
        self.excluded_from_push_all.is_none() && self.tag_patterns.is_none()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectSettingsChangeError {
    #[error(transparent)]
    Set(#[from] TagPatternSetError),
    #[error("each --tag-pattern needs its own name")]
    RepeatedName,
}

#[derive(Serialize)]
struct ProjectSettingsOutput<'a> {
    project_id: &'a str,
    excluded_from_push_all: bool,
    tag_patterns: Option<TagPatternsOutput>,
}

#[derive(Serialize)]
struct TagPatternsOutput {
    default: Option<String>,
    patterns: BTreeMap<String, String>,
}

pub fn run(id: &ProjectId, change: ProjectSettingsChange, json: bool) -> Result<String> {
    let client = ServerClient::connect()?;
    if !change.is_empty() {
        client.update_project_settings(v1::UpdateProjectSettingsRequest {
            project_id: id.to_string(),
            excluded_from_push_all: change.excluded_from_push_all,
            tag_patterns_update: change.tag_patterns,
        })?;
    }
    let settings = client.get_project_settings(v1::GetProjectSettingsRequest {
        project_id: id.to_string(),
    })?;
    let output = ProjectSettingsOutput {
        project_id: id.as_ref(),
        excluded_from_push_all: settings.excluded_from_push_all,
        tag_patterns: settings.tag_patterns.map(|patterns| TagPatternsOutput {
            default: patterns.default_name,
            patterns: patterns
                .patterns
                .into_iter()
                .map(|pattern| (pattern.name, pattern.template))
                .collect(),
        }),
    };
    if json {
        return Ok(serde_json::to_string_pretty(&output)?);
    }
    Ok(render_text(&output))
}

fn render_text(output: &ProjectSettingsOutput<'_>) -> String {
    let push_all = if output.excluded_from_push_all {
        "excluded"
    } else {
        "included"
    };
    let mut text = format!("Project {}\nPush-all: {push_all}\n", output.project_id);
    match &output.tag_patterns {
        None => text.push_str("Tag patterns: config.toml defaults"),
        Some(tag_patterns) => {
            text.push_str("Tag patterns:");
            let width = tag_patterns
                .patterns
                .keys()
                .map(String::len)
                .max()
                .unwrap_or(0);
            for (name, template) in &tag_patterns.patterns {
                let default = if tag_patterns.default.as_ref() == Some(name) {
                    " (default)"
                } else {
                    ""
                };
                let _ = write!(text, "\n  {name:<width$}  {template}{default}");
            }
        }
    }
    text
}
