use gtl_models::paths::AbsoluteFilePath;
use gtl_wire::{diff_target::DiffTarget, proto::diff_target::encode_diff_target, v1};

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
        target: Some(encode_diff_target(target)),
        name: name.map(str::to_string),
    };
    let render = v1::RenderDiffRequest {
        working_directory,
        target: Some(encode_diff_target(target)),
        name: name.map(str::to_string),
    };
    super::present(
        raw,
        |client| client.present_diff(present),
        |client| client.render_diff(render),
    )
}
