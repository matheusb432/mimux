use gtl_models::paths::AbsoluteFilePath;
use gtl_wire::v1;

use crate::cli::DiffTarget;

pub enum DiffOutcome {
    Rendered(AbsoluteFilePath),
    Empty,
    Forwarded,
}

pub fn run(
    root: &std::path::Path,
    target: &DiffTarget,
    name: Option<&str>,
    raw: bool,
) -> anyhow::Result<DiffOutcome> {
    let working_directory = root.to_string_lossy().into_owned();
    let present = v1::PresentDiffRequest {
        working_directory: working_directory.clone(),
        target: Some(grpc_target(target)),
        name: name.map(str::to_string),
    };
    let render = v1::RenderDiffRequest {
        working_directory,
        target: Some(grpc_target(target)),
        name: name.map(str::to_string),
    };
    super::present(
        raw,
        |client| client.present_diff(present),
        |client| client.render_diff(render),
    )
}

pub(crate) fn grpc_target(target: &DiffTarget) -> v1::DiffTarget {
    gtl_wire::proto::diff_target::encode_diff_target(&wire_target(target))
}

pub(crate) fn wire_target(target: &DiffTarget) -> gtl_wire::diff_target::DiffTarget {
    match target {
        DiffTarget::Unpushed { .. } => gtl_wire::diff_target::DiffTarget::Unpushed,
        DiffTarget::Base(revision) => gtl_wire::diff_target::DiffTarget::Base(revision.clone()),
        DiffTarget::Commit(revision) => gtl_wire::diff_target::DiffTarget::Commit(revision.clone()),
        DiffTarget::Range { range, .. } => gtl_wire::diff_target::DiffTarget::Range(range.clone()),
        DiffTarget::Merge { base, .. } => gtl_wire::diff_target::DiffTarget::Merge(base.clone()),
        DiffTarget::Last { count, .. } => gtl_wire::diff_target::DiffTarget::Last(*count),
    }
}
