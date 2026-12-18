//! Activity and push on the herdr-core lifecycle, including Codex's title while it works.

use std::time::Duration;

use mimux_wire::pb::{
    StartScratchTerminalSessionRequest,
    terminal_session_service_client::TerminalSessionServiceClient,
};

use super::{advanced_within, connect, enable_project_push, observed, subscribe};
use crate::{
    support::{
        self,
        push::{FakePushService, register_device},
    },
    terminal_endpoints::herdr_core::HerdrCoreFixture,
};

/// Types `line` into the session's terminal and presses Enter.
fn send_line(fixture: &HerdrCoreFixture, session: &str, line: &str) {
    let output = fixture
        .hc()
        .args(["send", session, line, "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

const FINISHED_TURN: &str = r"printf '\033]7501;state=working:app=codex\033\\'; sleep 0.2; printf '\033]7501;state=done:app=codex\033\\'";

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_finished_turn_advances_its_tabs_attention_and_pushes_once() {
    assert_push(FINISHED_TURN, "Codex finished").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_question_pushes_while_the_turn_is_still_working() {
    let question = r"printf '\033]7501;state=working:app=codex\033\\'; sleep 0.2; printf '\033]2;[ ! ] Action Required\007'; sleep 0.2; printf '\033]2;[ . ] Action Required\007'";
    assert_push(question, "Codex asks").await;
}

async fn assert_push(command: &str, expected: &str) {
    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let push_service = FakePushService::start().await;
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let device_secret = register_device(server.port(), push_service.port).await;
    // A scratch session takes the name a project would own, so it starts before the project.
    TerminalSessionServiceClient::new(support::connect(server.port()).await)
        .start_scratch_terminal_session(StartScratchTerminalSessionRequest {
            name_base: "work".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap();
    enable_project_push(server.port(), fixture.cwd.path()).await;
    let mut socket = connect(server.port()).await;
    subscribe(&mut socket, &["work"]).await;
    let initial = observed(&mut socket, "work").await.unwrap();

    send_line(&fixture, "work", r"printf '\a'; echo rang");
    send_line(&fixture, "work", command);
    advanced_within(&mut socket, "work", initial, Duration::from_secs(10)).await;
    assert!(push_service.wait_for(1, Duration::from_secs(8)).await);
    assert_eq!(
        push_service.payload(0, &device_secret)["notification"]["body"],
        expected
    );
    assert!(
        !push_service.wait_for(2, Duration::from_secs(2)).await,
        "the bell raised nothing and the program pushed once"
    );
}
