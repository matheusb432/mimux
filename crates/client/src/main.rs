//! sapp-client — the phone renderer (Leptos 0.8 CSR). Mounts the App; sapp-serve
//! serves the Trunk-built bundle. See ADR-0003 / the renderer spec.

mod app;
mod conn;
mod files;
mod input;
mod settings;
mod shared;
mod store;
mod summary;
mod tab_profiles;
mod terminal;
mod terminal_settings;
mod theme;
mod toasts;
mod transport;

use app::App;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}
