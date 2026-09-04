mod catalog;
mod draft;
mod editor;
mod placements;

pub(crate) use catalog::TerminalActionCatalogView;
pub(crate) use editor::{TerminalActionCreateView, TerminalActionEditorView};
use leptos::prelude::With as _;
use leptos_router::hooks::use_params_map;
use mimux_models::CmdPaletteActionId;
pub(crate) use placements::TerminalActionPlacementsView;

fn action_id_parameter() -> Option<CmdPaletteActionId> {
    use_params_map().with(|params| {
        params
            .get("action_id")
            .and_then(|value| value.parse::<i64>().ok())
            .and_then(|value| CmdPaletteActionId::try_new(value).ok())
    })
}
