//! Pushes a project's branch tip, or the commit a diff shows, to its upstream: the git module
//! prepares the push, the window asks to confirm it unless the user turned confirmation off, and
//! the module runs it while the window follows its progress.

use std::{cell::RefCell, rc::Rc, time::Duration};

use gtl_client::ViewerClientError;
use gtl_models::{failure::Failure, paths::RepositoryRoot};
use gtl_wire::viewer::{
    ViewerActiveView, ViewerViewIdentity,
    projects::ViewerProject,
    push::{
        CreateViewerPush, ViewerPushAvailability, ViewerPushPreview, ViewerPushRequest,
        ViewerPushStatus,
    },
};
use libadwaita::prelude::*;
use mimux_gui::git_viewer::labels::{error_text, plural, short_commit};

use super::{
    controller::Controller,
    diff_page::DiffPage,
    push_claims::{PushClaim, PushSourceKey},
};

/// Bounds how long the window follows a push it started.
const PUSH_FOLLOW_MAX: Duration = Duration::from_mins(30);
const POLL_QUEUED: Duration = Duration::from_secs(2);
const POLL_RUNNING: Duration = Duration::from_millis(500);
const POLLS_MAX: u32 = 2400;

#[derive(Clone, Debug)]
pub(super) enum PushSource {
    Project(RepositoryRoot),
    View(ViewerViewIdentity),
}

impl PushSource {
    fn claim_key(&self) -> PushSourceKey {
        match self {
            Self::Project(path) => PushSourceKey::Project(path.clone()),
            Self::View(identity) => PushSourceKey::Tab(identity.tab_id),
        }
    }

    fn request(&self) -> CreateViewerPush {
        match self {
            Self::Project(path) => CreateViewerPush::Project { path: path.clone() },
            Self::View(identity) => CreateViewerPush::View {
                identity: *identity,
            },
        }
    }
}

/// A project row's push button.
pub(super) fn button_for_project(
    controller: std::rc::Weak<Controller>,
    project: &ViewerProject,
    enabled: bool,
) -> gtk4::Button {
    let button = gtk4::Button::with_label("Push");
    button.add_css_class("git-push");
    let source = PushSource::Project(project.path.clone());
    let pushing = controller
        .upgrade()
        .is_some_and(|controller| controller.is_pushing(&source.claim_key()));
    button.set_sensitive(enabled && !pushing);
    button.set_tooltip_text(Some(if pushing {
        "Pushing commits…"
    } else {
        "Push the branch tip to its upstream"
    }));
    button.connect_clicked(move |_| {
        if let Some(controller) = controller.upgrade() {
            start(&controller, &source);
        }
    });
    button
}

/// Whether the shown view has commits to push, for the diff toolbar's button.
pub(super) fn check_availability(
    controller: &Rc<Controller>,
    page: &DiffPage,
    view: &ViewerActiveView,
) {
    if view.source != gtl_wire::viewer::ViewerViewSource::Repository {
        page.set_push_state(false, "Only diffs of a repository can push");
        return;
    }
    let identity = view.identity;
    controller.request(
        move |mut client| async move { client.get_push_availability(identity).await },
        |controller, result| {
            let Some(page) = controller.diff_page() else {
                return;
            };
            match result {
                Ok(state) => match state.availability {
                    ViewerPushAvailability::Available => page.set_push_state(
                        true,
                        "Push the selected commit, or the newest shown (Ctrl+Enter)",
                    ),
                    ViewerPushAvailability::NothingToPush => {
                        page.set_push_state(false, "No unpushed commits through this SHA");
                    }
                    ViewerPushAvailability::Blocked { failure } => {
                        page.set_push_state(false, &failure.to_string());
                    }
                },
                Err(error) => page.set_push_state(false, &error_text(&error)),
            }
        },
    );
}

/// Prepares a push from `source` and asks to confirm it.
pub(super) fn start(controller: &Rc<Controller>, source: &PushSource) {
    let Some(claim) = controller.claim_push(source.claim_key()) else {
        return;
    };
    let request = source.request();
    controller.request(
        move |mut client| async move {
            let push = client.create_push(request).await?;
            let status = client.get_push(push).await?;
            Ok((push, status))
        },
        move |controller, result| match result {
            Ok((push, ViewerPushStatus::Review(preview))) => {
                if preview.no_confirmation {
                    run(controller, claim, push);
                } else {
                    confirm(controller, claim, push, &preview);
                }
            }
            Ok((push, ViewerPushStatus::Queued | ViewerPushStatus::Running)) => {
                follow(controller, claim, push, false);
            }
            Ok((_, status)) => finish(controller, claim, Ok(status), false),
            Err(error) => {
                drop(claim);
                controller.error(&error);
            }
        },
    );
}

fn confirm(
    controller: &Rc<Controller>,
    claim: PushClaim,
    push: ViewerPushRequest,
    preview: &ViewerPushPreview,
) {
    let project = preview
        .project
        .as_ref()
        .map_or_else(|| preview.repository.to_string(), ToString::to_string);
    let commit = preview.commit.to_string();
    let heading = if preview.count == 1 {
        "Push 1 commit?".to_owned()
    } else {
        format!("Push {} commits?", preview.count)
    };
    let body = format!(
        "{project}\n{} → {}/{}\n\nCommits through {} will be pushed. Newer commits stay local.",
        preview.branch,
        preview.remote,
        preview.remote_branch,
        &commit[..commit.len().min(8)]
    );
    let dialog = libadwaita::AlertDialog::new(Some(&heading), Some(&body));
    dialog.add_responses(&[("cancel", "Cancel"), ("push", "Push")]);
    dialog.set_response_appearance("push", libadwaita::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("push"));
    dialog.set_close_response("cancel");
    dialog.set_extra_child(Some(&details(preview)));
    let weak = Rc::downgrade(controller);
    let claim = RefCell::new(Some(claim));
    dialog.connect_response(None, move |_, response| {
        let Some(controller) = weak.upgrade() else {
            return;
        };
        let Some(claim) = claim.take() else {
            return;
        };
        if response == "push" {
            run(&controller, claim, push);
        } else {
            drop(claim);
        }
    });
    dialog.present(Some(controller.window_widget()));
}

fn details(preview: &ViewerPushPreview) -> gtk4::Expander {
    let grid = gtk4::Grid::new();
    grid.set_column_spacing(12);
    grid.set_row_spacing(4);
    let mut rows: Vec<(&str, String)> = Vec::new();
    if let Some(project) = &preview.project {
        rows.push(("Project", project.to_string()));
    }
    rows.push(("Directory", preview.repository.to_string()));
    rows.push(("Branch", preview.branch.to_string()));
    if preview.remote_branch != preview.branch {
        rows.push(("Remote branch", preview.remote_branch.to_string()));
    }
    rows.push(("Commits to push", preview.count.to_string()));
    rows.push(("Remote", preview.remote.to_string()));
    rows.push(("Remote URL", preview.remote_url.to_string()));
    rows.push(("Selected SHA", preview.commit.to_string()));
    if !preview.uncommitted_paths.is_zero() {
        rows.push((
            "Uncommitted",
            format!(
                "{} stay local",
                plural(preview.uncommitted_paths.value(), "path", "paths")
            ),
        ));
    }
    for (index, (label, value)) in rows.into_iter().enumerate() {
        let Ok(row) = i32::try_from(index) else {
            break;
        };
        let name = gtk4::Label::new(Some(label));
        name.add_css_class("dim-label");
        name.set_xalign(1.0);
        let text = gtk4::Label::new(Some(&value));
        text.set_xalign(0.0);
        text.set_selectable(true);
        text.set_wrap(true);
        text.set_wrap_mode(gtk4::pango::WrapMode::Char);
        grid.attach(&name, 0, row, 1, 1);
        grid.attach(&text, 1, row, 1, 1);
    }
    let command = gtk4::Label::new(Some(&preview.command));
    command.add_css_class("monospace");
    command.add_css_class("git-command");
    command.set_selectable(true);
    command.set_wrap(true);
    command.set_wrap_mode(gtk4::pango::WrapMode::Char);
    command.set_xalign(0.0);
    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    content.append(&grid);
    content.append(&command);
    let expander = gtk4::Expander::new(Some("Details & command"));
    expander.set_child(Some(&content));
    expander
}

fn run(controller: &Rc<Controller>, claim: PushClaim, push: ViewerPushRequest) {
    follow(controller, claim, push, true);
}

/// Starts the push when `start`, then reads its status until it ends.
fn follow(controller: &Rc<Controller>, claim: PushClaim, push: ViewerPushRequest, start: bool) {
    controller.request_for(
        PUSH_FOLLOW_MAX,
        move |mut client| async move {
            let started = if start {
                client.start_push(push).await.err()
            } else {
                None
            };
            for _ in 0..POLLS_MAX {
                match client.get_push(push).await? {
                    ViewerPushStatus::Queued => tokio::time::sleep(POLL_QUEUED).await,
                    ViewerPushStatus::Running => tokio::time::sleep(POLL_RUNNING).await,
                    status => return Ok((status, started)),
                }
            }
            Err(ViewerClientError::Failed(Failure::Unavailable))
        },
        move |controller, result| match result {
            Ok((status, started)) => {
                if let (ViewerPushStatus::Review(_), Some(error)) = (&status, started) {
                    drop(claim);
                    controller.error(&error);
                    return;
                }
                finish(controller, claim, Ok(status), start);
            }
            Err(error) => finish(controller, claim, Err(error), start),
        },
    );
}

fn finish(
    controller: &Rc<Controller>,
    claim: PushClaim,
    result: Result<ViewerPushStatus, ViewerClientError>,
    started: bool,
) {
    drop(claim);
    match result {
        Ok(ViewerPushStatus::Succeeded) => controller.toast("Push completed."),
        Ok(ViewerPushStatus::Failed { failure }) => controller.toast(&failure.to_string()),
        Ok(ViewerPushStatus::Review(preview)) if started => controller.toast(&format!(
            "The push of {} did not start. Review it again.",
            short_commit(preview.commit.as_ref())
        )),
        Ok(_) => {}
        Err(error) => controller.toast(&format!(
            "{} The push may still be running; push again to check its result.",
            error_text(&error)
        )),
    }
    controller.reload_shell();
    controller.reload_projects();
}
