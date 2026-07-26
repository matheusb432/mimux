//! Mounts the Leptos CSR application served by `sapp-serve`.

mod app;
mod conn;
mod files;
mod input;
mod settings;
mod shared;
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
