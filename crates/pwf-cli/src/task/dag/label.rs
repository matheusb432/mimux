use pwf_models::task::TaskStatus;

use super::NodeFieldChoice;

pub(super) const DEPTH_LIMIT_LABEL: &str = "... [depth limit]";

pub(super) fn task_label(
    identifier: String,
    status: TaskStatus,
    title: &str,
    node_field: Option<NodeFieldChoice>,
) -> String {
    match node_field {
        None => identifier,
        Some(NodeFieldChoice::Title) if title.is_empty() => identifier,
        Some(NodeFieldChoice::Title) => {
            let mut label = identifier;
            label.reserve(1 + title.len());
            label.push(' ');
            label.push_str(title);
            label
        }
        Some(NodeFieldChoice::Status) => annotated_label(identifier, status.as_str()),
    }
}

pub(super) fn annotated_label(mut label: String, annotation: &str) -> String {
    label.reserve(3 + annotation.len());
    label.push_str(" [");
    label.push_str(annotation);
    label.push(']');
    label
}
