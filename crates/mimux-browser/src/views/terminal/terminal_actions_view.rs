mod catalog;
mod catalog_tour;
mod draft;
mod editor;
mod editor_tour;
mod placements;
mod placements_tour;

pub(crate) use catalog::TerminalActionCatalogView;
pub(crate) use editor::{TerminalActionCreateView, TerminalActionEditorView};
use leptos::prelude::With as _;
use leptos_router::hooks::use_params_map;
use mimux_models::TerminalActionId;
pub(crate) use placements::TerminalActionPlacementsView;

fn action_id_parameter() -> Option<TerminalActionId> {
    use_params_map().with(|params| {
        params
            .get("action_id")
            .and_then(|value| value.parse::<i64>().ok())
            .and_then(|value| TerminalActionId::try_new(value).ok())
    })
}
