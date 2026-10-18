mod preview;
#[path = "../src/views/projects/project_icon_catalog.rs"]
mod project_icon_catalog;
#[allow(
    dead_code,
    unused_imports,
    reason = "the gallery renders a subset of the production shared components"
)]
#[path = "../src/shared"]
mod shared {
    pub(crate) mod browser_storage;
    pub(crate) mod error;
    pub(crate) mod sequence;
    pub(crate) mod theme;
    pub(crate) mod toast;
    pub(crate) mod ui;
}
mod stories;
mod tab_rail_multi_option;
mod xterm_preview;

fn main() {
    holt_book::run_book();
}
