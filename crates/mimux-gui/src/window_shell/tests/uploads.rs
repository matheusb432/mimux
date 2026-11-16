//! Where finished and cancelled uploads land as tabs close.

use super::*;
use crate::window_shell::uploads::{self, UploadReply, UploadRequest};

#[test]
fn a_finished_upload_pastes_nothing_into_a_terminal_that_is_not_attached() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    let update = NativeTabUpdate {
        close: Vec::new(),
        create: vec![session_tab("atlas", Some("ATL"))],
        order: vec!["1:atlas".to_owned()],
    };
    window.render(|reply| RenderRequest::UpdateTabs(update, reply));
    let atlas = window.session("atlas");
    window.shell.select(atlas);

    // Nothing answers, so the terminal keeps reattaching and would drop a paste.
    assert!(
        window
            .shell
            .drop_files(vec![PathBuf::from("/tmp/notes.md")])
    );
    let id = std::iter::from_fn(|| window.events.try_recv().ok())
        .find_map(|event| match event {
            ShellEvent::Upload(UploadRequest::Send(batch)) => Some(batch.id),
            _ => None,
        })
        .unwrap();
    window.shell.take_effects();
    let stored = "/srv/atlas/.mimux/uploaded/notes.md";
    window
        .shell
        .handle(ShellCommand::Upload(UploadReply::Finished {
            id,
            outcomes: vec![uploads::FileOutcome::Stored(stored.to_owned())],
        }));

    let status = window.shell.upload_status().unwrap();
    assert_eq!(
        status.text,
        "Uploaded 1 file; atlas is reconnecting, so its path was not pasted"
    );
    assert_eq!(status.state, uploads::UploadStatusState::Failed);
    assert_eq!(
        status.detail.as_deref(),
        Some(format!("Stored at:\n{stored}").as_str())
    );
    assert!(
        !window
            .shell
            .take_effects()
            .contains(&WindowEffect::FocusTerminal)
    );
}

#[test]
fn closing_the_tab_an_upload_lands_on_cancels_it_and_closing_another_does_not() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    let update = NativeTabUpdate {
        close: Vec::new(),
        create: vec![
            session_tab("atlas", Some("ATL")),
            session_tab("quill", Some("ATL")),
        ],
        order: vec!["1:atlas".to_owned(), "1:quill".to_owned()],
    };
    window.render(|reply| RenderRequest::UpdateTabs(update, reply));
    let atlas = window.session("atlas");
    let quill = window.session("quill");
    window.shell.select(atlas);
    assert!(
        window
            .shell
            .drop_files(vec![PathBuf::from("/tmp/notes.md")])
    );
    let cancellation = std::iter::from_fn(|| window.events.try_recv().ok())
        .find_map(|event| match event {
            ShellEvent::Upload(UploadRequest::Send(batch)) => Some(batch.cancellation),
            _ => None,
        })
        .unwrap();

    window.shell.close_by_user(quill);
    assert!(!cancellation.is_cancelled());
    window.shell.close_by_user(atlas);
    assert!(cancellation.is_cancelled());
}
