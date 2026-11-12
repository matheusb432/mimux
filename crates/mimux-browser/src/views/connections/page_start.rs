//! How this page started, which it reports to its server once paired, so a page the system ended
//! can be told apart from one the app or the user reloaded.
//!
//! A session-storage marker outlives each page within its browsing session. A page marks it open
//! when it starts and closed when it unloads, and the app adds its reason before it replaces the
//! page, so the next page knows how the one before it ended.

use std::{cell::Cell, fmt, str::FromStr};

use leptos::task::spawn_local;
use mimux_client::{MimuxClient, request};
use mimux_models::connections::client_start::{
    ClientStart, PageNavigation, PageRestartReason, PreviousPageEnd,
};
use mimux_wire::pb;
use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};

use crate::shared::{error::log_warning, grpc::RequestError};

const PAGE_LIFE_STORAGE_KEY: &str = "mimux.pageLife";

thread_local! {
    static PAGE_START_RECORDED: Cell<bool> = const { Cell::new(false) };
    static PAGE_START_UNREPORTED: Cell<Option<ClientStart>> = const { Cell::new(None) };
}

/// What the marker records about the latest page of the browsing session.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct PageLife {
    unloaded: bool,
    restart_reason: Option<PageRestartReason>,
}

impl FromStr for PageLife {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (state, reason) = value
            .split_once(' ')
            .map_or((value, None), |(state, reason)| (state, Some(reason)));
        let unloaded = match state {
            "open" => false,
            "closed" => true,
            _ => return Err(()),
        };
        let restart_reason = reason.map(parse_restart_reason).transpose()?;
        Ok(Self {
            unloaded,
            restart_reason,
        })
    }
}

impl fmt::Display for PageLife {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(if self.unloaded { "closed" } else { "open" })?;
        match self.restart_reason {
            Some(reason) => write!(formatter, " {}", restart_reason_name(reason)),
            None => Ok(()),
        }
    }
}

const fn restart_reason_name(reason: PageRestartReason) -> &'static str {
    match reason {
        PageRestartReason::ServerContractChanged => "server-contract-changed",
        PageRestartReason::ConnectionRestored => "connection-restored",
        PageRestartReason::Paired => "paired",
        PageRestartReason::ComputerSwitched => "computer-switched",
        PageRestartReason::ComputerFellBack => "computer-fell-back",
        PageRestartReason::ComputerForgotten => "computer-forgotten",
    }
}

fn parse_restart_reason(name: &str) -> Result<PageRestartReason, ()> {
    match name {
        "server-contract-changed" => Ok(PageRestartReason::ServerContractChanged),
        "connection-restored" => Ok(PageRestartReason::ConnectionRestored),
        "paired" => Ok(PageRestartReason::Paired),
        "computer-switched" => Ok(PageRestartReason::ComputerSwitched),
        "computer-fell-back" => Ok(PageRestartReason::ComputerFellBack),
        "computer-forgotten" => Ok(PageRestartReason::ComputerForgotten),
        _ => Err(()),
    }
}

/// Reads a navigation timing `type`; a prerendered page, the only other kind, was navigated to.
fn parse_page_navigation(kind: &str) -> PageNavigation {
    match kind {
        "reload" => PageNavigation::Reload,
        "back_forward" => PageNavigation::BackForward,
        _ => PageNavigation::Navigate,
    }
}

/// Decides how this page started from its navigation and the marker the page before it left.
fn decide_client_start(navigation: PageNavigation, previous: Option<PageLife>) -> ClientStart {
    ClientStart {
        navigation,
        previous_page_end: match previous {
            None => PreviousPageEnd::None,
            Some(life) if life.unloaded => PreviousPageEnd::Unloaded,
            Some(_) => PreviousPageEnd::Vanished,
        },
        restart_reason: previous.and_then(|life| life.restart_reason),
    }
}

/// Records how this page started and marks it open until it unloads. Later calls do nothing.
pub(crate) fn record_page_start() {
    if PAGE_START_RECORDED.replace(true) {
        return;
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    let previous = read_page_life();
    let navigation = window
        .performance()
        .map(|performance| performance.get_entries_by_type("navigation").get(0))
        .filter(|entry| !entry.is_undefined())
        .and_then(|entry| js_sys::Reflect::get(&entry, &JsValue::from_str("type")).ok())
        .and_then(|kind| kind.as_string())
        .map_or(PageNavigation::Navigate, |kind| {
            parse_page_navigation(&kind)
        });
    PAGE_START_UNREPORTED.set(Some(decide_client_start(navigation, previous)));
    write_page_life(PageLife::default());
    follow_page_unload(&window);
}

/// Notes why the app is about to replace this page, for the page that replaces it.
pub(crate) fn record_page_restart(reason: PageRestartReason) {
    let life = read_page_life().unwrap_or_default();
    write_page_life(PageLife {
        restart_reason: Some(reason),
        ..life
    });
}

/// Sends how this page started to `client`'s server, once per page.
pub(crate) fn report_page_start(client: &MimuxClient) {
    let Some(start) = PAGE_START_UNREPORTED.take() else {
        return;
    };
    let mut connections = client.connections();
    spawn_local(async move {
        if let Err(status) = connections
            .report_client_start(request(pb::ReportClientStartRequest::from(start)))
            .await
        {
            log_warning(
                "reporting how this page started failed",
                RequestError::from(status),
            );
        }
    });
}

fn follow_page_unload(window: &web_sys::Window) {
    let unloaded = Closure::<dyn Fn()>::new(|| {
        let life = read_page_life().unwrap_or_default();
        write_page_life(PageLife {
            unloaded: true,
            ..life
        });
    });
    // A page the back-forward cache restores runs on, so it is open again with no restart.
    let restored = Closure::<dyn Fn(web_sys::PageTransitionEvent)>::new(
        |event: web_sys::PageTransitionEvent| {
            if event.persisted() {
                write_page_life(PageLife::default());
            }
        },
    );
    let _ = window.add_event_listener_with_callback("pagehide", unloaded.as_ref().unchecked_ref());
    let _ = window.add_event_listener_with_callback("pageshow", restored.as_ref().unchecked_ref());
    // The marker follows the page until it unloads, so its listeners live as long as the page.
    unloaded.forget();
    restored.forget();
}

fn session_storage() -> Option<web_sys::Storage> {
    web_sys::window().and_then(|window| window.session_storage().ok().flatten())
}

fn read_page_life() -> Option<PageLife> {
    session_storage()?
        .get_item(PAGE_LIFE_STORAGE_KEY)
        .ok()
        .flatten()?
        .parse()
        .ok()
}

fn write_page_life(life: PageLife) {
    if let Some(storage) = session_storage() {
        let _ = storage.set_item(PAGE_LIFE_STORAGE_KEY, &life.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_keeps_how_a_page_ended_and_why_the_app_replaced_it() {
        for life in [
            PageLife::default(),
            PageLife {
                unloaded: true,
                restart_reason: None,
            },
            PageLife {
                unloaded: true,
                restart_reason: Some(PageRestartReason::ComputerFellBack),
            },
            PageLife {
                unloaded: false,
                restart_reason: Some(PageRestartReason::ServerContractChanged),
            },
        ] {
            assert_eq!(life.to_string().parse(), Ok(life));
        }
        for unreadable in ["", "true", "closed  paired", "open restarted"] {
            assert_eq!(unreadable.parse::<PageLife>(), Err(()), "{unreadable:?}");
        }
    }

    #[test]
    fn a_page_still_marked_open_ended_without_unloading() {
        let start = |previous| decide_client_start(PageNavigation::Reload, previous);

        assert_eq!(start(None).previous_page_end, PreviousPageEnd::None);
        assert_eq!(
            start(Some(PageLife::default())).previous_page_end,
            PreviousPageEnd::Vanished
        );
        let restarted = start(Some(PageLife {
            unloaded: true,
            restart_reason: Some(PageRestartReason::ConnectionRestored),
        }));
        assert_eq!(restarted.previous_page_end, PreviousPageEnd::Unloaded);
        assert_eq!(
            restarted.restart_reason,
            Some(PageRestartReason::ConnectionRestored)
        );
    }

    #[test]
    fn navigation_timing_names_how_the_browser_reached_the_page() {
        for (kind, navigation) in [
            ("navigate", PageNavigation::Navigate),
            ("reload", PageNavigation::Reload),
            ("back_forward", PageNavigation::BackForward),
            ("prerender", PageNavigation::Navigate),
        ] {
            assert_eq!(parse_page_navigation(kind), navigation);
        }
    }
}
