//! Client-side fetch for the Summary tab's session list. Returns `None` on any
//! transport/decode failure — the caller degrades to an empty list ("no
//! sessions yet"), so the error carries no signal.

use wire::SessionInfo;

/// GET `/sessions`.
pub async fn fetch_sessions() -> Option<Vec<SessionInfo>> {
    let resp = gloo_net::http::Request::get("/sessions")
        .send()
        .await
        .ok()?;
    resp.json::<Vec<SessionInfo>>().await.ok()
}
