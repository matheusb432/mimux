//! Rapid session switching must settle to exactly one interactive socket.
//!
//! Every switch opens a new PTY socket. If the old ones are not closed, the
//! phone accumulates zombie sockets and the multiplexer eventually gives up;
//! this drives a hundred transitions and asserts the tail state.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileSeed, ServerOptions},
    console, fixtures, handles, poll, touch,
};
use playwright_rs::expect;
use serde::Deserialize;

use crate::support::{Spec, expect_attached};

/// How many switches to drive.
const TRANSITIONS: usize = 100;
/// Every tenth transition uses the swipe gesture instead of a tab tap, so both
/// switch paths are exercised.
const SWIPE_EVERY: usize = 10;

/// Installs a `WebSocket` proxy that records every socket the page opens, so
/// the spec can inspect their end state.
const RECORD_SOCKETS: &str = r"
    const native = window.WebSocket;
    window.__stressSockets = [];
    window.WebSocket = new Proxy(native, {
        construct(target, args) {
            const socket = new target(...args);
            window.__stressSockets.push(socket);
            return socket;
        },
    });
";

/// The tail state of every socket the page opened.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct SocketStates {
    total: usize,
    connecting: usize,
    open: usize,
    /// Whether every socket but the last is closing or closed.
    obsolete: bool,
}

#[tokio::test]
async fn rapid_switching_settles_to_one_interactive_socket() -> Result<()> {
    let Some(spec) = Spec::start("terminal_switch_stress").await? else {
        return Ok(());
    };

    let outcome = async {
        let names: Vec<String> = (0..8).map(|index| format!("stress-{index}")).collect();
        let borrowed: Vec<&str> = names.iter().map(String::as_str).collect();

        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        spec.session.context.add_init_script(RECORD_SOCKETS).await?;

        let server = app::start(ServerOptions {
            multiplexer: Some(fixtures::zellij(&borrowed)?),
            profile: Some(ProfileSeed {
                profile_name: "stress".into(),
                project_session_names: names.clone(),
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;

        page.goto(&server.url(&format!("/?term={}", names[0])), None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;

        for transition in 1..=TRANSITIONS {
            let name = &names[transition % names.len()];
            if transition % SWIPE_EVERY == 0 {
                touch::swipe_left(page, handles::APPBAR).await?;
            } else {
                page.locator(format!("{} button", handles::terminal_tab(name)))
                    .first()
                    .click(None)
                    .await?;
            }
            expect(page.locator(handles::APP_TITLE))
                .to_have_text(name)
                .await?;
        }

        let expected = SocketStates {
            total: TRANSITIONS + 1,
            connecting: 0,
            open: 1,
            obsolete: true,
        };
        poll::until(
            "the socket set to settle to exactly one open connection",
            Duration::from_secs(15),
            || async {
                let states: SocketStates = page
                    .evaluate(
                        r"() => {
                            const states = window.__stressSockets.map((s) => s.readyState);
                            return {
                                total: states.length,
                                connecting: states.filter(
                                    (s) => s === WebSocket.CONNECTING).length,
                                open: states.filter((s) => s === WebSocket.OPEN).length,
                                obsolete: states.slice(0, -1).every(
                                    (s) => s === WebSocket.CLOSING || s === WebSocket.CLOSED),
                            };
                        }",
                        None::<&()>,
                    )
                    .await?;
                Ok(states == expected)
            },
        )
        .await?;

        // The surviving socket is the interactive one: typing still reaches the
        // terminal and echoes back.
        expect_attached(&page.locator(handles::XTERM_HELPER_TEXTAREA)).await?;
        page.locator(handles::XTERM_HELPER_TEXTAREA).focus().await?;
        page.keyboard().type_text("stable", None).await?;
        expect(page.locator(handles::XTERM_ROWS))
            .to_contain_text("stable")
            .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}
