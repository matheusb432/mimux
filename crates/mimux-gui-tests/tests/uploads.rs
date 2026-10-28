#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drops and picks files on the window shell's session tabs against a real server, as the GTK
//! window forwards them, and reads what reaches each tab's terminal; see [`Fixture`] for the
//! profiles, projects, and sessions.

use std::path::{Path, PathBuf};

use mimux_gui::{
    tab_terminal::TabTerminal,
    window_shell::{
        WindowEffect, WindowShell,
        palette::{PaletteCommand, PalettePage},
        uploads::{DropCardView, UploadStatusState, UploadStatusView},
    },
};
use mimux_models::terminal::shell_escaped_path;
use mimux_terminal_engine::FrameRow;
use mimux_wire::pb;
use support::desktop::{Fixture, shows, tab, type_into};

mod support;

/// Invented files to drop, in a directory of their own.
struct Files {
    directory: tempfile::TempDir,
}

impl Files {
    fn new() -> Self {
        Self {
            directory: tempfile::tempdir().unwrap(),
        }
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.directory.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn folder(&self, name: &str) -> PathBuf {
        let path = self.directory.path().join(name);
        std::fs::create_dir(&path).unwrap();
        path
    }
}

/// The terminal's rows joined without line breaks, so a line the terminal wrapped reads whole.
fn screen_text(terminal: &TabTerminal) -> String {
    terminal
        .frame()
        .with_frame(|frame| frame.rows().iter().map(FrameRow::text).collect::<String>())
}

fn shows_line(shell: &WindowShell, session: &str, line: &str) -> bool {
    tab(shell, session)
        .and_then(|id| shell.terminal(id))
        .is_some_and(|terminal| screen_text(terminal).contains(line))
}

/// What the palette's Upload files row says, while it shows one.
fn upload_row_detail(shell: &WindowShell) -> Option<String> {
    shell
        .palette_view()?
        .rows
        .into_iter()
        .find(|row| row.title.text == "Upload files…")
        .map(|row| row.detail.text)
}

fn finished_status(shell: &WindowShell) -> Option<UploadStatusView> {
    shell
        .upload_status()
        .filter(|status| status.finished())
        .cloned()
}

/// The folder a project's uploads land in on this machine.
async fn upload_folder(fixture: &mut Fixture, project: &str) -> PathBuf {
    let mut projects = fixture.client.projects();
    let project = fixture
        .window
        .during(projects.get_project(pb::GetProjectRequest {
            project_id: project.to_owned(),
        }))
        .await
        .unwrap()
        .into_inner()
        .project
        .unwrap();
    Path::new(&project.directory).join(".mimux/uploaded")
}

#[tokio::test(flavor = "multi_thread")]
async fn files_dropped_on_a_projects_session_upload_and_paste_their_stored_paths() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let alpha = tab(&fixture.window.shell, "alpha").unwrap();
    fixture.window.shell.select(alpha);
    let files = Files::new();
    let log = files.file("flaky run (2).log", "an invented run log\n");
    let photos = files.folder("photos");

    assert!(fixture.window.shell.begin_drag());
    assert!(fixture.window.shell.count_dragged_files(2));
    fixture
        .window
        .until("named the upload folder on the drop card", |shell| {
            matches!(
                shell.drop_card(),
                Some(DropCardView::Upload { folder: Some(folder), .. })
                    if folder.ends_with("/alpha/.mimux/uploaded")
            )
        })
        .await;
    let card = fixture.window.shell.drop_card();
    assert!(
        matches!(
            &card,
            Some(DropCardView::Upload { title, project, host: None, note, .. })
                if title == "Drop to upload 2 files"
                    && project == "alpha"
                    && note == "Their paths are pasted into alpha once they arrive."
        ),
        "{card:?}"
    );

    assert!(fixture.window.shell.drop_files(vec![log, photos]));
    assert_eq!(fixture.window.shell.drop_card(), None);
    fixture
        .window
        .until("finished uploading", |shell| {
            finished_status(shell).is_some()
        })
        .await;
    let status = finished_status(&fixture.window.shell).unwrap();
    assert_eq!(
        status.text,
        "Uploaded 1 of 2 files, path pasted; photos failed"
    );
    assert_eq!(status.state, UploadStatusState::Failed);
    assert_eq!(
        status.detail.as_deref(),
        Some("photos: folders cannot be uploaded")
    );
    assert!(
        fixture
            .window
            .shell
            .take_effects()
            .contains(&WindowEffect::FocusTerminal),
        "the shown terminal takes the keyboard back"
    );

    let stored = upload_folder(&mut fixture, "ALP")
        .await
        .join("flaky run (2).log");
    assert_eq!(
        std::fs::read_to_string(&stored).unwrap(),
        "an invented run log\n"
    );
    type_into(&fixture.window.shell, "alpha", "\n");
    let echoed = format!("ECHO {}", shell_escaped_path(stored.to_str().unwrap()));
    fixture
        .window
        .until("echoed the pasted path", |shell| {
            shows_line(shell, "alpha", &echoed)
        })
        .await;

    fixture.window.shell.clear_upload_status(status.id);
    assert_eq!(fixture.window.shell.upload_status(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn picked_files_paste_into_the_tab_the_palette_showed_even_after_switching() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let alpha = tab(&fixture.window.shell, "alpha").unwrap();
    let beta = tab(&fixture.window.shell, "beta").unwrap();
    fixture.window.shell.select(alpha);
    fixture.window.shell.request_palette(PalettePage::Sessions);
    fixture
        .window
        .until("offered to upload files for alpha", |shell| {
            upload_row_detail(shell).as_deref()
                == Some("Into alpha’s upload folder on this machine, then pastes their paths into alpha")
        })
        .await;
    let shell = &mut fixture.window.shell;
    shell.palette_command(PaletteCommand::SetText("upload".to_owned()));
    shell.palette_command(PaletteCommand::Activate);
    assert!(
        shell
            .take_effects()
            .contains(&WindowEffect::PickFiles(alpha))
    );
    fixture
        .window
        .until("closed the palette", |shell| shell.palette_view().is_none())
        .await;

    let files = Files::new();
    let notes = files.file("notes.md", "invented notes\n");
    fixture.window.shell.upload_picked(alpha, vec![notes]);
    // The batch finishes only once the window answers the desktop, after alpha stopped showing.
    fixture.window.shell.select(beta);
    fixture
        .window
        .until("finished uploading", |shell| {
            finished_status(shell).is_some()
        })
        .await;
    let status = finished_status(&fixture.window.shell).unwrap();
    assert_eq!(status.text, "Uploaded 1 file, path pasted");
    assert_eq!(status.state, UploadStatusState::Succeeded);
    assert!(
        !fixture
            .window
            .shell
            .take_effects()
            .contains(&WindowEffect::FocusTerminal),
        "beta keeps the keyboard"
    );

    let stored = upload_folder(&mut fixture, "ALP").await.join("notes.md");
    for session in ["alpha", "beta"] {
        type_into(&fixture.window.shell, session, "\n");
    }
    let echoed = format!("ECHO {}", stored.to_str().unwrap());
    fixture
        .window
        .until("echoed the pasted path in alpha", |shell| {
            shows_line(shell, "alpha", &echoed)
        })
        .await;
    fixture
        .window
        .until("echoed beta's empty line", |shell| {
            shows(shell, "beta", "ECHO")
        })
        .await;
    assert!(!shows(&fixture.window.shell, "beta", "notes.md"));
}

#[tokio::test(flavor = "multi_thread")]
async fn files_dropped_on_a_scratch_session_paste_their_own_paths() {
    let mut fixture = Fixture::start_quake("").await;
    fixture
        .window
        .until("attached its scratch session", |shell| {
            shows(shell, "quake", "ATTACHED quake")
        })
        .await;
    let files = Files::new();
    let first = files.file("first draft.txt", "invented\n");
    let second = files.file("second.txt", "invented\n");

    assert!(fixture.window.shell.begin_drag());
    assert!(fixture.window.shell.count_dragged_files(2));
    assert!(matches!(
        fixture.window.shell.drop_card(),
        Some(DropCardView::Paste { title, .. }) if title == "Drop to paste 2 paths"
    ));
    assert!(
        fixture
            .window
            .shell
            .drop_files(vec![first.clone(), second.clone()])
    );
    assert_eq!(fixture.window.shell.upload_status(), None);

    type_into(&fixture.window.shell, "quake", "\n");
    let echoed = format!(
        "ECHO {} {}",
        shell_escaped_path(first.to_str().unwrap()),
        second.to_str().unwrap()
    );
    fixture
        .window
        .until("echoed the original paths", |shell| {
            shows_line(shell, "quake", &echoed)
        })
        .await;
}
