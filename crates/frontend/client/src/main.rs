//! Mounts the Leptos CSR application served by `mimux-serve`.

mod app;
mod entities;
mod pages;
mod shared;

use app::App;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}
