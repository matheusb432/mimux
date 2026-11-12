//! Mounts the Leptos CSR application served by `mimux-server`.

mod app;
#[cfg(test)]
mod pwa_assets;
mod shared;
mod views;

use app::App;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}
