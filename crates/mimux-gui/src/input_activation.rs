//! The xdg-activation token that lets another application's window come forward on Wayland when
//! the owner's click or key in this window asks it to.

use gtk4::{gdk, gio, prelude::*};
use mimux_models::apps::AppActivationToken;

/// The token the Wayland compositor gives this window for the click or key being handled. The
/// compositor honors one only from the focused client with a recent input serial, so it is asked
/// for while the input is handled. Other displays give none: X11's startup notification announces
/// a launch, not a raise.
pub(crate) fn app_activation_token(display: &gdk::Display) -> Option<AppActivationToken> {
    if display.type_().name() != "GdkWaylandDisplay" {
        return None;
    }
    let token = display
        .app_launch_context()
        .startup_notify_id(None::<&gio::AppInfo>, &[])?;
    AppActivationToken::try_new(token.into())
        .inspect_err(
            |error| tracing::warn!(%error, "revealing without the input's activation token"),
        )
        .ok()
}
