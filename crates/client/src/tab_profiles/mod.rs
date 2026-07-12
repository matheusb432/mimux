//! Server-persisted tab-profile settings: named groups of "fixed" terminal
//! tabs, stored in a TOML file on the box (not localStorage) so every device
//! sees the same profiles. `TabProfilesCtx` mirrors `terminal_settings.rs`'s
//! Ctx-plus-Callback shape, but round-trips through the server instead of
//! local storage — refreshed via a trigger signal the `LocalResource` reads,
//! the same pattern `files/mod.rs`'s directory listing already uses.

pub mod api;
pub mod edit;

use leptos::{prelude::*, task::spawn_local};
use wire::TabProfilesConfig;

use crate::toasts::ToastsCtx;

#[derive(Clone, Copy)]
pub struct TabProfilesCtx {
    pub config: Signal<Option<TabProfilesConfig>>,
    pub set_active_profile: Callback<String>,
    pub ensure_tab_persisted: Callback<String>,
    /// `(next config, success-toast label)` — the label shows on a confirmed write.
    pub replace: Callback<(TabProfilesConfig, String)>,
}

pub fn provide_tab_profiles() -> TabProfilesCtx {
    let refresh = RwSignal::new(0u32);
    let toasts = use_context::<ToastsCtx>().expect("ToastsCtx");
    let fetched = LocalResource::new(move || {
        refresh.get();
        async move { api::fetch_tab_profiles().await }
    });

    let ctx = TabProfilesCtx {
        config: Signal::derive(move || fetched.get().flatten()),
        set_active_profile: Callback::new(move |profile: String| {
            spawn_local(async move {
                match api::set_active_profile(&profile).await {
                    Ok(_) => {
                        toasts.success(format!("Switched to \"{profile}\""));
                        refresh.update(|n| *n += 1);
                    }
                    Err(e) => toasts.error(e.to_string()),
                }
            });
        }),
        ensure_tab_persisted: Callback::new(move |tab: String| {
            spawn_local(async move {
                // Silent, best-effort background sync (a tab auto-joining the
                // active profile) — no toast either way.
                if api::add_active_tab(&tab).await.is_ok() {
                    refresh.update(|n| *n += 1);
                }
            });
        }),
        replace: Callback::new(move |(next, success_msg): (TabProfilesConfig, String)| {
            spawn_local(async move {
                match api::replace_tab_profiles(&next).await {
                    Ok(_) => {
                        toasts.success(success_msg);
                        refresh.update(|n| *n += 1);
                    }
                    Err(e) => toasts.error(e.to_string()),
                }
            });
        }),
    };
    provide_context(ctx);
    ctx
}
