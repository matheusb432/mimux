//! Mounts the Leptos CSR application served by `mimux-server`.

mod app;
#[cfg(test)]
mod pwa_assets;
mod shared;
mod views;

use app::App;

/// Panics on purpose, so a browser check sees what a panic leaves; debug builds only.
///
/// # Panics
///
/// Always, which is its purpose.
#[cfg(all(debug_assertions, target_arch = "wasm32"))]
#[wasm_bindgen::prelude::wasm_bindgen]
#[expect(
    clippy::panic,
    reason = "the browser check of the panic notice needs a panic"
)]
pub fn mimux_panic_for_check() {
    panic!("a client event check asked for this panic");
}

fn main() {
    shared::panic_notice::install();
    leptos::mount::mount_to_body(App);
}
