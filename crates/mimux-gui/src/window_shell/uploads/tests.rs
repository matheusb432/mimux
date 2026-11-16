#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

use std::path::Path;

use mimux_application::ghostty::ports::NativeTabProject;
use mimux_models::{
    HostSession, Project, ProjectAppearance, ProjectColor, ProjectMuxSessionName, ProjectName,
    ProjectPath, ProjectStatus,
    project::upload_directory::{ProjectUploadDirectory, ProjectUploadDirectoryKind},
};

use super::*;
use crate::{
    test_fixtures::{host, local, project_id, remote},
    window_shell::palette::UploadOffer,
};

fn atlas() -> NativeTabProject {
    NativeTabProject {
        id: project_id("ATL"),
        name: ProjectName::try_new("Atlas".to_owned()).unwrap(),
        appearance: ProjectAppearance::default(),
    }
}

fn tab(id: u64) -> NativeTabId {
    NativeTabId::for_tests(id)
}

fn drop_tab<'a>(
    session: &'a HostSession,
    project: Option<&'a NativeTabProject>,
    terminal: TerminalReadiness,
) -> DropTab<'a> {
    DropTab {
        id: tab(3),
        session,
        project,
        terminal,
    }
}

fn upload_target(session: HostSession) -> UploadTarget {
    UploadTarget {
        tab: tab(3),
        session,
        project: atlas(),
    }
}

fn atlas_project(upload_directory: ProjectUploadDirectory) -> Project {
    Project::new(
        atlas().id,
        ProjectName::try_new("atlas".to_owned()).unwrap(),
        ProjectMuxSessionName::try_new("atlas".to_owned()).unwrap(),
        ProjectPath::try_new("/home/demo/code/atlas".into()).unwrap(),
        None,
        ProjectStatus::Active,
    )
    .with_upload_directory(upload_directory)
}

fn absolute_inbox() -> ProjectUploadDirectory {
    ProjectUploadDirectory::try_new(
        ProjectUploadDirectoryKind::Absolute,
        "/srv/inbox".to_owned(),
    )
    .unwrap()
}

#[test]
fn a_projects_session_uploads_on_its_own_machine() {
    let project = atlas();
    for session in [local("atlas-3"), remote("laptop", "atlas-3")] {
        assert_eq!(
            drop_plan(
                Some(drop_tab(
                    &session,
                    Some(&project),
                    TerminalReadiness::Attached
                )),
                Some(3),
                false
            ),
            DropPlan::Upload(upload_target(session.clone()))
        );
    }
}

#[test]
fn a_session_outside_every_project_pastes_here_and_refuses_on_another_host() {
    let notes = local("notes");
    assert_eq!(
        drop_plan(
            Some(drop_tab(&notes, None, TerminalReadiness::Attached)),
            None,
            true
        ),
        DropPlan::PasteOriginal {
            tab: tab(3),
            session: notes.clone(),
        }
    );
    let remote_notes = remote("laptop", "notes");
    let refusal = DropRefusal::NoProject(remote_notes.clone());
    assert_eq!(
        drop_plan(
            Some(drop_tab(&remote_notes, None, TerminalReadiness::Attached)),
            Some(1),
            false
        ),
        DropPlan::Refuse(refusal.clone())
    );
    assert_eq!(refusal.title(), "Can’t upload to notes");
    assert_eq!(
        refusal.reason(),
        "notes runs on laptop outside any project, so it has no upload folder. Drop on a \
         project’s session, or on a session on this machine."
    );
}

#[test]
fn stopped_tabs_missing_tabs_busy_uploads_and_large_drops_refuse() {
    let project = atlas();
    let session = local("atlas-3");
    assert_eq!(
        drop_plan(None, Some(1), false),
        DropPlan::Refuse(DropRefusal::NoSession)
    );
    assert_eq!(
        drop_plan(
            Some(drop_tab(
                &session,
                Some(&project),
                TerminalReadiness::Stopped
            )),
            Some(1),
            false
        ),
        DropPlan::Refuse(DropRefusal::Stopped(session.clone()))
    );
    assert_eq!(
        drop_plan(
            Some(drop_tab(
                &session,
                Some(&project),
                TerminalReadiness::Attached
            )),
            Some(1),
            true
        ),
        DropPlan::Refuse(DropRefusal::Uploading)
    );
    assert_eq!(
        drop_plan(
            Some(drop_tab(
                &session,
                Some(&project),
                TerminalReadiness::Attached
            )),
            Some(DROPPED_FILES_MAX + 1),
            false
        ),
        DropPlan::Refuse(DropRefusal::TooManyFiles)
    );
    assert!(matches!(
        drop_plan(
            Some(drop_tab(
                &session,
                Some(&project),
                TerminalReadiness::Attached
            )),
            Some(DROPPED_FILES_MAX),
            false
        ),
        DropPlan::Upload(_)
    ));
}

#[test]
fn a_reconnecting_terminal_takes_uploads_but_no_paths_pasted_now() {
    let project = atlas();
    let atlas_3 = local("atlas-3");
    assert_eq!(
        drop_plan(
            Some(drop_tab(
                &atlas_3,
                Some(&project),
                TerminalReadiness::Reconnecting
            )),
            Some(1),
            false
        ),
        DropPlan::Upload(upload_target(atlas_3))
    );
    let notes = local("notes");
    let refusal = DropRefusal::Reconnecting(notes.clone());
    assert_eq!(
        drop_plan(
            Some(drop_tab(&notes, None, TerminalReadiness::Reconnecting)),
            Some(1),
            false
        ),
        DropPlan::Refuse(refusal.clone())
    );
    assert_eq!(refusal.title(), "notes is reconnecting");
    assert_eq!(
        refusal.reason(),
        "Its terminal would drop the paths meanwhile. Drop the files again once it reconnects."
    );
}

#[test]
fn only_an_attached_terminal_takes_a_paste() {
    assert_eq!(paste_blocker(Some(TerminalReadiness::Attached)), None);
    assert_eq!(
        paste_blocker(Some(TerminalReadiness::Reconnecting)),
        Some(UnpastedTab::Reconnecting)
    );
    assert_eq!(
        paste_blocker(Some(TerminalReadiness::Stopped)),
        Some(UnpastedTab::Stopped)
    );
    assert_eq!(paste_blocker(None), Some(UnpastedTab::Closed));
}

#[test]
fn pasted_paths_are_escaped_and_space_separated_without_a_line_break() {
    assert_eq!(
        pasted_paths([
            "/home/demo/code/atlas/.mimux/uploaded/flaky-run.log",
            "/home/demo/code/atlas/.mimux/uploaded/upload timeout (2).png",
        ]),
        r"/home/demo/code/atlas/.mimux/uploaded/flaky-run.log /home/demo/code/atlas/.mimux/uploaded/upload\ timeout\ \(2\).png"
    );
    assert_eq!(pasted_paths(["/tmp/one"]), "/tmp/one");
    assert_eq!(pasted_paths([]), "");
}

#[test]
fn the_card_names_this_machines_folder_but_none_on_another_host() {
    let home = Path::new("/home/demo");
    let relative = atlas_project(ProjectUploadDirectory::default());
    assert_eq!(
        upload_folder(&relative, None, Some(home)).as_deref(),
        Some("~/code/atlas/.mimux/uploaded")
    );
    assert_eq!(
        upload_folder(&relative, None, Some(Path::new("/home/other"))).as_deref(),
        Some("/home/demo/code/atlas/.mimux/uploaded")
    );
    // Another host resolves its own copy of the project's setting.
    assert_eq!(
        upload_folder(&relative, Some(&host("laptop")), Some(home)),
        None
    );
    let absolute = atlas_project(absolute_inbox());
    assert_eq!(
        upload_folder(&absolute, None, Some(home)).as_deref(),
        Some("/srv/inbox")
    );
    assert_eq!(
        upload_folder(&absolute, Some(&host("laptop")), Some(home)),
        None
    );
}

#[test]
fn the_drop_card_counts_the_files_and_shows_the_destination_once_read() {
    let target = upload_target(remote("laptop", "atlas-3"));
    let plan = DropPlan::Upload(target);
    let mut uploads = Uploads::default();
    assert_eq!(uploads.card(&plan, None), None);

    let request = UploadDestinationRequest {
        project: atlas().id,
        host: Some(host("laptop")),
    };
    assert_eq!(
        uploads.begin_drag(&plan),
        Some(UploadRequest::Destination(request.clone()))
    );
    let card = |title: &str, project: &str, folder: Option<&str>| DropCardView::Upload {
        title: title.to_owned(),
        project: project.to_owned(),
        color: ProjectColor::default(),
        host: Some(host("laptop")),
        folder: folder.map(str::to_owned),
        note: "Their paths are pasted into atlas-3 once they arrive.".to_owned(),
    };
    assert_eq!(
        uploads.card(&plan, None),
        Some(card("Drop to upload files", "ATL", None))
    );

    uploads.count_dragged(3);
    let reply = UploadReply::Destination {
        request,
        destination: UploadDestination {
            project_name: "atlas".to_owned(),
            folder: Some(".mimux/uploaded".to_owned()),
        },
    };
    assert!(uploads.reply(reply).is_none());
    assert_eq!(
        uploads.card(&plan, None),
        Some(card(
            "Drop to upload 3 files",
            "atlas",
            Some(".mimux/uploaded")
        ))
    );

    uploads.end_drag();
    assert_eq!(uploads.card(&plan, None), None);
}

#[test]
fn the_drop_card_says_when_paths_paste_as_they_are_or_why_the_drop_is_refused() {
    let mut uploads = Uploads::default();
    let paste = DropPlan::PasteOriginal {
        tab: tab(3),
        session: local("notes"),
    };
    assert_eq!(uploads.begin_drag(&paste), None);
    uploads.count_dragged(1);
    assert!(matches!(
        uploads.card(&paste, None),
        Some(DropCardView::Paste { title, .. }) if title == "Drop to paste 1 path"
    ));

    let refused = DropPlan::Refuse(DropRefusal::NoProject(remote("laptop", "notes")));
    assert_eq!(uploads.begin_drag(&refused), None);
    assert!(matches!(
        uploads.card(&refused, None),
        Some(DropCardView::Refused { title, .. }) if title == "Can’t upload to notes"
    ));
}

fn sent(request: UploadRequest) -> UploadBatch {
    match request {
        UploadRequest::Send(batch) => Some(batch),
        UploadRequest::Destination(_) => None,
    }
    .unwrap()
}

/// Starts a batch of `files` into atlas from `session`, returning its id.
fn start(uploads: &mut Uploads, session: HostSession, files: usize) -> UploadBatchId {
    let paths: Vec<PathBuf> = (0..files)
        .map(|index| PathBuf::from(format!("/tmp/file-{index}")))
        .collect();
    let host = session.host().cloned();
    let batch = sent(uploads.start(upload_target(session), paths.clone(), None));
    let id = uploads.status().unwrap().id;
    assert_eq!(
        (batch.id, batch.project, batch.host, batch.files),
        (id, atlas().id, host, paths)
    );
    id
}

#[test]
fn closing_the_tab_a_batch_landed_on_stops_its_upload() {
    let mut uploads = Uploads::default();
    let batch = sent(uploads.start(
        upload_target(local("atlas-3")),
        vec![PathBuf::from("/tmp/notes.md")],
        None,
    ));
    assert_eq!(batch.cancellation, batch.cancellation.clone());
    assert_ne!(batch.cancellation, UploadCancellation::default());

    uploads.tab_closed(tab(4));
    assert!(!batch.cancellation.is_cancelled());
    uploads.tab_closed(tab(3));
    assert!(batch.cancellation.is_cancelled());
    assert!(
        uploads.running(),
        "the batch runs until it reports what it stored"
    );
}

#[test]
fn a_batch_reports_progress_then_its_result() {
    let mut uploads = Uploads::default();
    let id = start(&mut uploads, remote("laptop", "atlas-3"), 3);
    assert!(uploads.running());
    let status = uploads.status().unwrap();
    assert_eq!(status.text, "Uploading 3 files to laptop");
    assert_eq!(status.state, UploadStatusState::Running { percent: 0 });

    let progress = UploadReply::Progress {
        id,
        done_bytes: 7,
        total_bytes: 10,
    };
    assert!(uploads.reply(progress).is_none());
    assert_eq!(
        uploads.status().unwrap().state,
        UploadStatusState::Running { percent: 70 }
    );
    uploads.clear_status(id);
    assert!(uploads.status().is_some(), "a running batch's status stays");

    let outcomes = vec![
        FileOutcome::Stored("/srv/a".to_owned()),
        FileOutcome::Stored("/srv/b".to_owned()),
        FileOutcome::Stored("/srv/c".to_owned()),
    ];
    let batch = uploads
        .reply(UploadReply::Finished { id, outcomes })
        .unwrap();
    assert!(!uploads.running());
    assert_eq!(
        batch.stored().collect::<Vec<_>>(),
        ["/srv/a", "/srv/b", "/srv/c"]
    );
    uploads.report(&batch, Ok(()));
    let status = uploads.status().unwrap();
    assert_eq!(status.text, "Uploaded 3 files, paths pasted");
    assert_eq!(status.state, UploadStatusState::Succeeded);
    assert!(status.finished());

    uploads.clear_status(id);
    assert_eq!(uploads.status(), None);
}

#[test]
fn local_batches_name_the_project_and_late_reports_change_nothing() {
    let mut uploads = Uploads::default();
    let first = start(&mut uploads, local("atlas-3"), 1);
    assert_eq!(uploads.status().unwrap().text, "Uploading 1 file to ATL");
    let finished = uploads.reply(UploadReply::Finished {
        id: first,
        outcomes: vec![FileOutcome::Stored("/srv/a".to_owned())],
    });
    uploads.report(&finished.unwrap(), Ok(()));
    assert_eq!(
        uploads.status().unwrap().text,
        "Uploaded 1 file, path pasted"
    );

    let second = start(&mut uploads, local("atlas-3"), 1);
    assert!(
        uploads
            .reply(UploadReply::Finished {
                id: first,
                outcomes: Vec::new(),
            })
            .is_none()
    );
    uploads.clear_status(first);
    assert_eq!(uploads.status().unwrap().id, second);
}

fn finished_text(outcomes: Vec<FileOutcome>, pasted: Result<(), UnpastedTab>) -> UploadStatusView {
    let mut uploads = Uploads::default();
    let id = start(&mut uploads, local("atlas-3"), outcomes.len());
    let batch = uploads
        .reply(UploadReply::Finished { id, outcomes })
        .unwrap();
    uploads.report(&batch, pasted);
    uploads.status().unwrap().clone()
}

fn failed(name: &str) -> FileOutcome {
    FileOutcome::Failed {
        name: name.to_owned(),
        reason: "folders cannot be uploaded".to_owned(),
    }
}

#[test]
fn a_result_names_failures_and_paths_no_tab_took() {
    let partial = finished_text(
        vec![
            FileOutcome::Stored("/srv/a".to_owned()),
            failed("photos"),
            FileOutcome::Stored("/srv/c".to_owned()),
        ],
        Ok(()),
    );
    assert_eq!(
        partial.text,
        "Uploaded 2 of 3 files, paths pasted; photos failed"
    );
    assert_eq!(partial.state, UploadStatusState::Failed);
    assert_eq!(
        partial.detail.as_deref(),
        Some("photos: folders cannot be uploaded")
    );

    let two_failed = finished_text(
        vec![
            FileOutcome::Stored("/srv/a".to_owned()),
            failed("photos"),
            failed("music"),
        ],
        Ok(()),
    );
    assert_eq!(
        two_failed.text,
        "Uploaded 1 of 3 files, path pasted; 2 failed"
    );

    let none = finished_text(vec![failed("photos")], Err(UnpastedTab::Closed));
    assert_eq!(none.text, "Could not upload photos");
    let none = finished_text(vec![failed("photos"), failed("music")], Ok(()));
    assert_eq!(none.text, "Could not upload 2 files");

    let stored = || FileOutcome::Stored("/srv/a".to_owned());
    for (unpasted, outcomes, text) in [
        (
            UnpastedTab::Reconnecting,
            vec![stored()],
            "Uploaded 1 file; atlas-3 is reconnecting, so its path was not pasted",
        ),
        (
            UnpastedTab::Stopped,
            vec![stored(), stored()],
            "Uploaded 2 files; atlas-3 stopped, so their paths were not pasted",
        ),
        (
            UnpastedTab::Closed,
            vec![stored(), failed("photos")],
            "Uploaded 1 of 2 files; atlas-3 closed before its path was pasted; photos failed",
        ),
    ] {
        let status = finished_text(outcomes, Err(unpasted));
        assert_eq!(status.text, text);
        assert_eq!(status.state, UploadStatusState::Failed);
        assert!(
            status
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("Stored at:\n/srv/a")),
            "{status:?}"
        );
    }
}

#[test]
fn a_refused_pick_shows_why_and_fades() {
    let mut uploads = Uploads::default();
    uploads.refuse(&DropRefusal::Stopped(local("atlas-3")));
    let status = uploads.status().unwrap().clone();
    assert_eq!(status.text, "atlas-3 is stopped");
    assert_eq!(
        status.detail.as_deref(),
        Some("Reopen it, then drop the files again.")
    );
    assert!(status.finished());
    uploads.clear_status(status.id);
    assert_eq!(uploads.status(), None);
}

#[test]
fn a_pick_refused_while_a_batch_runs_shows_until_it_fades_then_the_batch_shows_again() {
    let mut uploads = Uploads::default();
    let batch = start(&mut uploads, local("atlas-3"), 2);
    uploads.refuse(&DropRefusal::Uploading);
    let refusal = uploads.status().unwrap().clone();
    assert_eq!(refusal.text, "Still uploading");

    let progress = UploadReply::Progress {
        id: batch,
        done_bytes: 1,
        total_bytes: 2,
    };
    assert!(uploads.reply(progress).is_none());
    assert_eq!(uploads.status(), Some(&refusal));

    uploads.clear_status(refusal.id);
    let status = uploads.status().unwrap();
    assert_eq!(status.id, batch);
    assert_eq!(status.state, UploadStatusState::Running { percent: 50 });
}

#[test]
fn the_palette_offers_uploads_unless_no_session_shows() {
    let target = upload_target(remote("laptop", "atlas-3"));
    assert_eq!(
        upload_offer(&DropPlan::Upload(target), None),
        UploadOffer::Available(
            "Into ATL’s upload folder on laptop, then pastes their paths into atlas-3".to_owned()
        )
    );
    assert_eq!(
        upload_offer(
            &DropPlan::PasteOriginal {
                tab: tab(3),
                session: local("notes"),
            },
            None
        ),
        UploadOffer::Available("Pastes their paths into notes".to_owned())
    );
    assert_eq!(
        upload_offer(&DropPlan::Refuse(DropRefusal::NoSession), None),
        UploadOffer::Unavailable
    );
    assert_eq!(
        upload_offer(&DropPlan::Refuse(DropRefusal::Uploading), None),
        UploadOffer::Refused(
            "Still uploading. Wait until the current upload finishes, then drop these files \
             again."
                .to_owned()
        )
    );
}
