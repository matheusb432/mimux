use std::{num::NonZeroU32, path::Path};

use gtl_models::projects::scope::ProjectScopeFilter;
use gtl_wire::{
    diff_target::DiffTarget,
    proto::{diff_target::encode_diff_target, project_scope::encode_scope_filter},
    v1,
};

use crate::commands::diff::DiffOutcome;

pub fn run_scan(
    root: impl AsRef<Path>,
    last: Option<NonZeroU32>,
    include_worktrees: bool,
    raw: bool,
) -> anyhow::Result<DiffOutcome> {
    let root = std::path::absolute(root.as_ref())?
        .to_string_lossy()
        .into_owned();
    let target = encode_diff_target(&last.map_or(DiffTarget::Unpushed, DiffTarget::Last));
    let present = v1::PresentSubrepositoryDiffsRequest {
        root: root.clone(),
        target: Some(target.clone()),
        include_linked_worktrees: include_worktrees,
    };
    let render = v1::RenderSubrepositoryDiffsRequest {
        root,
        target: Some(target),
        include_linked_worktrees: include_worktrees,
    };
    super::present(
        raw,
        |client| client.present_subrepository_diffs(present),
        |client| client.render_subrepository_diffs(render),
    )
}

pub fn run_managed_all(
    root: impl AsRef<Path>,
    scope_filter: ProjectScopeFilter,
    raw: bool,
) -> anyhow::Result<DiffOutcome> {
    let root = std::path::absolute(root.as_ref())?
        .to_string_lossy()
        .into_owned();
    let presentation_root = root.clone();
    let scope_filter = i32::from(encode_scope_filter(scope_filter));
    super::present(
        raw,
        |client| {
            client.present_project_repository_diffs(v1::PresentProjectRepositoryDiffsRequest {
                root: presentation_root,
                scope_filter,
            })
        },
        |client| {
            client.render_project_repository_diffs(v1::RenderProjectRepositoryDiffsRequest {
                root,
                scope_filter,
            })
        },
    )
}
