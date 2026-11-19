use anyhow::{Context as _, Result};
use gtl_models::projects::{
    catalogue::{ProjectCollectionError, ProjectId},
    scope::ProjectScope,
};
use gtl_wire::{
    proto::project_scope::{decode_scope, encode_scope},
    v1::{self, update_project_scope_request::Update},
};
use serde::Serialize;

use crate::server_client::ServerClient;

pub enum ProjectScopeAction {
    Show,
    Set(ProjectScope),
    Clear,
}

#[derive(Serialize)]
struct ProjectScopeReport<'a> {
    project_ids: Option<&'a [ProjectId]>,
}

/// Builds the scope for `project scope set`, counting repeated IDs once.
pub fn scope_from_arguments(
    mut ids: Vec<ProjectId>,
) -> Result<ProjectScope, ProjectCollectionError> {
    ids.sort();
    ids.dedup();
    ProjectScope::try_new(ids)
}

/// Applies `action` and renders the resulting scope.
pub fn run(action: ProjectScopeAction, json: bool) -> Result<String> {
    let client = ServerClient::connect()?;
    let scope = match action {
        ProjectScopeAction::Show => client
            .get_project_scope()?
            .scope
            .map(decode_scope)
            .transpose()
            .context("the git module returned an invalid project scope")?,
        ProjectScopeAction::Set(scope) => {
            client.update_project_scope(v1::UpdateProjectScopeRequest {
                update: Some(Update::Scope(encode_scope(&scope))),
            })?;
            Some(scope)
        }
        ProjectScopeAction::Clear => {
            client.update_project_scope(v1::UpdateProjectScopeRequest {
                update: Some(Update::Clear(v1::Empty {})),
            })?;
            None
        }
    };
    render(scope.as_ref(), json)
}

fn render(scope: Option<&ProjectScope>, json: bool) -> Result<String> {
    if json {
        return Ok(serde_json::to_string_pretty(&ProjectScopeReport {
            project_ids: scope.map(ProjectScope::as_slice),
        })?);
    }
    Ok(scope.map_or_else(
        || "No default project scope: no mimux profile is active".to_owned(),
        |scope| {
            let ids = scope
                .as_slice()
                .iter()
                .map(AsRef::as_ref)
                .collect::<Vec<&str>>();
            format!("Default project scope: {}", ids.join(", "))
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(values: &[&str]) -> Vec<ProjectId> {
        values
            .iter()
            .map(|value| ProjectId::try_new(*value).unwrap())
            .collect()
    }

    #[test]
    fn set_arguments_count_repeated_ids_once() {
        let scope = scope_from_arguments(ids(&["WEB", "API", "WEB"])).unwrap();

        assert_eq!(scope.as_slice(), ids(&["API", "WEB"]));
    }

    #[test]
    fn reports_render_the_scope_or_its_absence_in_text_and_json() {
        let scope = scope_from_arguments(ids(&["WEB", "API"])).unwrap();

        assert_eq!(
            render(Some(&scope), false).unwrap(),
            "Default project scope: API, WEB"
        );
        assert_eq!(
            render(None, false).unwrap(),
            "No default project scope: no mimux profile is active"
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&render(Some(&scope), true).unwrap())
                .unwrap(),
            serde_json::json!({"project_ids": ["API", "WEB"]})
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&render(None, true).unwrap()).unwrap(),
            serde_json::json!({"project_ids": null})
        );
    }
}
