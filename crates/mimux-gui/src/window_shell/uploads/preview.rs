//! What files would do before they land: the drop card while they hover over the terminal, and
//! the palette's Upload files row.

use std::path::Path;

use mimux_models::{Project, ProjectColor, RemoteHost, terminal_catalog::TerminalCatalog};

use super::{DropPlan, DropRefusal, Uploads, catalog_project_name};
use crate::window_shell::palette::UploadOffer;

/// The folder the drop card names for `project`'s uploads: on this machine the folder they land
/// in, with `home` shown as `~`; none on another host, which resolves the setting of its own copy
/// of the project.
#[must_use]
pub fn upload_folder(
    project: &Project,
    host: Option<&RemoteHost>,
    home: Option<&Path>,
) -> Option<String> {
    if host.is_some() {
        return None;
    }
    let folder = project.upload_directory().resolve(project.path());
    let under_home = home.and_then(|home| folder.strip_prefix(home).ok());
    Some(match under_home {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => folder.display().to_string(),
    })
}

/// What the drop card over the terminal says while files hover over it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DropCardView {
    Upload {
        title: String,
        project: String,
        color: ProjectColor,
        /// The machine that stores the files; `None` is this one.
        host: Option<RemoteHost>,
        folder: Option<String>,
        note: String,
    },
    Paste {
        title: String,
        note: String,
    },
    Refused {
        title: String,
        reason: String,
    },
}

impl Uploads {
    /// What the drop card says for `plan` while files hover; `catalog` names projects until the
    /// destination arrives.
    #[must_use]
    pub fn card(&self, plan: &DropPlan, catalog: Option<&TerminalCatalog>) -> Option<DropCardView> {
        let drag = self.drag.as_ref()?;
        Some(match plan {
            DropPlan::Upload(target) => {
                let destination = drag
                    .destination
                    .as_ref()
                    .filter(|(request, _)| {
                        request.project == target.project.id
                            && request.host.as_ref() == target.host()
                    })
                    .and_then(|(_, destination)| destination.as_ref());
                let project = destination.map_or_else(
                    || catalog_project_name(catalog, &target.project.id),
                    |destination| destination.project_name.clone(),
                );
                let session = target.session.name();
                DropCardView::Upload {
                    title: match drag.files {
                        Some(1) => "Drop to upload 1 file".to_owned(),
                        Some(files) => format!("Drop to upload {files} files"),
                        None => "Drop to upload files".to_owned(),
                    },
                    project,
                    color: target.project.appearance.color(),
                    host: target.host().cloned(),
                    folder: destination.and_then(|destination| destination.folder.clone()),
                    note: if drag.files == Some(1) {
                        format!("Its path is pasted into {session} once it arrives.")
                    } else {
                        format!("Their paths are pasted into {session} once they arrive.")
                    },
                }
            }
            DropPlan::PasteOriginal { session, .. } => DropCardView::Paste {
                title: match drag.files {
                    Some(1) => "Drop to paste 1 path".to_owned(),
                    Some(files) => format!("Drop to paste {files} paths"),
                    None => "Drop to paste their paths".to_owned(),
                },
                note: format!(
                    "{} runs on this machine outside any project, so the files stay where they \
                     are and their paths are pasted into it.",
                    session.name()
                ),
            },
            DropPlan::Refuse(refusal) => DropCardView::Refused {
                title: refusal.title(),
                reason: refusal.reason(),
            },
        })
    }
}

/// What the palette's Upload files row offers for `plan`.
pub(in crate::window_shell) fn upload_offer(
    plan: &DropPlan,
    catalog: Option<&TerminalCatalog>,
) -> UploadOffer {
    match plan {
        DropPlan::Upload(target) => UploadOffer::Available(format!(
            "Into {}’s upload folder on {}, then pastes their paths into {}",
            catalog_project_name(catalog, &target.project.id),
            machine_name(target.host()),
            target.session.name()
        )),
        DropPlan::PasteOriginal { session, .. } => {
            UploadOffer::Available(format!("Pastes their paths into {}", session.name()))
        }
        DropPlan::Refuse(DropRefusal::NoSession) => UploadOffer::Unavailable,
        DropPlan::Refuse(refusal) => {
            UploadOffer::Refused(format!("{}. {}", refusal.title(), refusal.reason()))
        }
    }
}

fn machine_name(host: Option<&RemoteHost>) -> String {
    host.map_or_else(|| "this machine".to_owned(), ToString::to_string)
}
