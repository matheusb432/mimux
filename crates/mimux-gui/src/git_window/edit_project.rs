//! Edits a project's comparison branch, which its diff compares against when the branch has no
//! upstream, and whether pushes from the window ask to confirm for it.

use std::rc::Rc;

use gtl_client::ViewerClientError;
use gtl_models::{failure::Failure, paths::ProjectName, projects::comparison::ComparisonBranch};
use gtl_wire::viewer::{
    EditSettingsRequest, FieldUpdate,
    projects::{UpdateViewerProject, ViewerProject},
};
use libadwaita::prelude::*;
use mimux_gui::git_viewer::labels::error_text;

use super::{controller::Controller, projects_page::ProjectsPage};

const BRANCH_INVALID: &str = "Enter a local branch name, such as main or release/next.";

pub(super) fn open(controller: &Rc<Controller>, page: &Rc<ProjectsPage>, project: &ViewerProject) {
    let settings = controller.settings();
    let skip_confirmation = settings.as_ref().map(|settings| {
        settings
            .viewer_push_no_confirmation_projects
            .contains(&project.name)
    });
    let dialog = libadwaita::AlertDialog::new(Some(&format!("Edit {}", project.name)), None);
    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    let branch_label = gtk4::Label::new(Some("Comparison branch"));
    branch_label.add_css_class("heading");
    branch_label.set_xalign(0.0);
    let branch = gtk4::Entry::new();
    branch.set_text(project.comparison_branch.as_ref());
    branch.set_placeholder_text(Some("main"));
    let hint = gtk4::Label::new(Some("Used when the current branch has no upstream."));
    hint.add_css_class("dim-label");
    hint.set_xalign(0.0);
    let no_confirmation = gtk4::CheckButton::with_label("Push from this window without confirming");
    no_confirmation.set_active(skip_confirmation.unwrap_or(false));
    no_confirmation.set_sensitive(skip_confirmation.is_some());
    let error = gtk4::Label::new(None);
    error.add_css_class("error");
    error.set_xalign(0.0);
    error.set_wrap(true);
    for widget in [
        branch_label.upcast_ref::<gtk4::Widget>(),
        branch.upcast_ref(),
        hint.upcast_ref(),
        no_confirmation.upcast_ref(),
        error.upcast_ref(),
    ] {
        content.append(widget);
    }
    dialog.set_extra_child(Some(&content));
    dialog.add_responses(&[("cancel", "Cancel"), ("save", "Save")]);
    dialog.set_response_appearance("save", libadwaita::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    dialog.set_response_enabled("save", false);
    let original = project.comparison_branch.clone();
    let dirty = {
        let dialog = dialog.clone();
        let branch = branch.clone();
        let no_confirmation = no_confirmation.clone();
        let original = original.to_string();
        move || {
            let changed = branch.text().trim() != original
                || skip_confirmation.is_some_and(|skip| no_confirmation.is_active() != skip);
            dialog.set_response_enabled("save", changed);
        }
    };
    let changed = dirty.clone();
    branch.connect_changed(move |_| changed());
    no_confirmation.connect_toggled(move |_| dirty());

    let weak_controller = Rc::downgrade(controller);
    let weak_page = Rc::downgrade(page);
    let path = project.path.clone();
    let name = project.name.clone();
    dialog.connect_response(None, move |dialog, response| {
        if response != "save" {
            return;
        }
        let (Some(controller), Some(page)) = (weak_controller.upgrade(), weak_page.upgrade())
        else {
            return;
        };
        let Ok(chosen) = ComparisonBranch::try_new(branch.text().trim().to_owned()) else {
            error.set_text(BRANCH_INVALID);
            dialog.present(Some(controller.window_widget()));
            return;
        };
        let confirmation = skip_confirmation
            .filter(|skip| *skip != no_confirmation.is_active())
            .map(|_| no_confirmation.is_active());
        save(
            &controller,
            &page,
            &path,
            &name,
            &original,
            chosen,
            confirmation,
        );
    });
    dialog.present(Some(controller.window_widget()));
}

fn save(
    controller: &Rc<Controller>,
    page: &Rc<ProjectsPage>,
    path: &gtl_models::paths::RepositoryRoot,
    name: &ProjectName,
    original: &ComparisonBranch,
    chosen: ComparisonBranch,
    skip_confirmation: Option<bool>,
) {
    let request = UpdateViewerProject {
        path: path.clone(),
        comparison_branch: if chosen == *original {
            FieldUpdate::Unchanged
        } else {
            FieldUpdate::Update(chosen)
        },
        expected_comparison_branch: original.clone(),
    };
    let weak = Rc::downgrade(page);
    let name = name.clone();
    controller.request(
        move |mut client| async move { client.update_project(request).await },
        move |controller, result| {
            match result {
                Ok(()) => {}
                Err(ViewerClientError::Failed(Failure::InvalidRequest { field }))
                    if field == "comparison_branch" =>
                {
                    controller.toast(BRANCH_INVALID);
                    return;
                }
                Err(error) => {
                    controller.toast(&error_text(&error));
                    return;
                }
            }
            let Some(skip) = skip_confirmation else {
                if let Some(page) = weak.upgrade() {
                    page.reload();
                }
                return;
            };
            let mut names = controller.settings().map_or_else(Vec::new, |settings| {
                settings.viewer_push_no_confirmation_projects
            });
            names.retain(|listed| *listed != name);
            if skip {
                names.push(name);
                names.sort();
            }
            let weak = weak.clone();
            controller.edit_settings(
                EditSettingsRequest {
                    viewer_push_no_confirmation_projects: FieldUpdate::Update(names),
                    ..EditSettingsRequest::default()
                },
                move |controller, result| {
                    if let Err(error) = result {
                        controller.error(&error);
                    }
                    if let Some(page) = weak.upgrade() {
                        page.reload();
                    }
                },
            );
        },
    );
}
