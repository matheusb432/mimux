//! The Branches panel scenes of `mimux-gui dev-agents`: eighteen invented projects, seven with
//! something to see, drawn in the panel at the side panel slot's opening width over the
//! terminal's flat background, alone or with Push all asking to confirm.

use std::{path::PathBuf, process::ExitCode, time::Duration};

use gtk4::{glib, prelude::*};
use gtl_models::{
    git::{AheadBehind, CommitCount},
    projects::catalogue::ProjectId,
    repository::{
        PathCount,
        status::StatusChanges,
        worktree_status::{BaseDivergence, UpstreamDivergence},
    },
};
use mimux_gui::window_shell::agents::{
    BranchMark, BranchPush, BranchRowView, BranchesView, PushAllView, RemoteLabel, WorktreeLineView,
};
use mimux_models::{ProjectAppearance, ProjectColor, ProjectIcon, ghostty::config::GhosttyConfig};

use super::{SETTLE_DURATION, WINDOW_HEIGHT_PX};
use crate::{
    branches_panel::BranchesPanel,
    dev_glass_light::{self, GlassLightPreset},
    dev_scene, motion,
    overlay_layer::OverlayLayer,
    side_panel_view::{SLOT_WIDTH_DEFAULT_PX, SlotPanel},
    style::{self, ChromeColors},
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.DevAgents.Branches";

/// Draws `view` in the panel alone and writes it to `output`.
pub(super) fn run(
    view: BranchesView,
    output: PathBuf,
    light: GlassLightPreset,
) -> anyhow::Result<ExitCode> {
    dev_scene::run(APPLICATION_ID, move |application, exit| {
        if let Some(display) = gtk4::gdk::Display::default() {
            style::load(
                &display,
                ChromeColors::from_config(&GhosttyConfig::default()),
            );
            dev_glass_light::load(&display, light);
        }
        let layer = OverlayLayer::new();
        let panel = BranchesPanel::new(&layer, std::rc::Rc::new(|_| {}));
        panel.show(&view);
        let widget = panel.widget();
        widget.set_size_request(SLOT_WIDTH_DEFAULT_PX, WINDOW_HEIGHT_PX);
        layer.set_child(&widget);
        let window = gtk4::ApplicationWindow::builder()
            .application(application)
            .decorated(false)
            .default_width(SLOT_WIDTH_DEFAULT_PX)
            .default_height(WINDOW_HEIGHT_PX)
            .child(layer.widget())
            .build();
        window.present();
        let exit = exit.clone();
        let captured = window.clone();
        motion::after_frames(window.upcast_ref(), Duration::ZERO, move || {
            glib::spawn_future_local(async move {
                let _kept = (panel, layer);
                glib::timeout_future(SETTLE_DURATION).await;
                exit.report(dev_scene::write_picture(&captured, &output).await);
                captured.close();
            });
        });
        Ok(())
    })
}

/// An invented project's ID, name, icon, and color.
type Project = (&'static str, &'static str, &'static str, (u8, u8, u8));

const PROJECTS: [Project; 18] = [
    ("ATL", "atlas", "compass", (0xe5, 0x60, 0x4f)),
    ("BAS", "basalt", "mountain", (0xa4, 0x8c, 0xf2)),
    ("COB", "cobalt", "gem", (0x5b, 0x8d, 0xef)),
    ("EMB", "ember", "flame", (0xee, 0x8a, 0x3c)),
    ("FRN", "fern", "leaf", (0x7c, 0xc3, 0x5a)),
    ("HBR", "harbor", "anchor", (0x45, 0xc4, 0xa0)),
    ("JUN", "juniper", "tree-pine", (0x4f, 0xa8, 0x6b)),
    ("KST", "kestrel-flight-recorder", "bird", (0xc9, 0x7b, 0x5d)),
    ("LUM", "lumen", "lamp", (0xe8, 0xc5, 0x4a)),
    ("MDW", "meadow", "sprout", (0x9b, 0xd1, 0x6c)),
    (
        "NAV",
        "navigator-telemetry-dashboard",
        "radar",
        (0x6c, 0xc4, 0xd9),
    ),
    ("ORB", "orbit", "orbit", (0x4d, 0xb6, 0xe6)),
    ("PYL", "pylon", "radio", (0xd0, 0x6f, 0xb4)),
    ("QUL", "quill", "feather", (0xd8, 0xa6, 0x57)),
    ("SAB", "sable", "moon", (0x8a, 0x93, 0xa8)),
    ("TDE", "tide", "waves", (0x3f, 0x9f, 0xd8)),
    ("VSP", "vesper", "star", (0xf2, 0x9c, 0x6b)),
    ("WLW", "willow", "flower", (0xc8, 0x8a, 0xe8)),
];

fn remote(remote: RemoteLabel, ahead: u64, behind: u64) -> BranchMark {
    BranchMark::Remote {
        remote,
        ahead,
        behind,
    }
}

fn other_box() -> RemoteLabel {
    RemoteLabel::Other("gus".to_owned())
}

fn worktree(
    branch: &str,
    (ahead, behind): (u64, u64),
    local_only: u64,
    changed: u64,
) -> WorktreeLineView {
    WorktreeLineView {
        branch: branch.to_owned(),
        base: "main".to_owned(),
        base_divergence: BaseDivergence::Counted(AheadBehind {
            ahead: CommitCount::new(ahead),
            behind: CommitCount::new(behind),
        }),
        upstream: UpstreamDivergence::NoUpstream {
            local_only: CommitCount::new(local_only),
        },
        changes: if changed == 0 {
            StatusChanges::Clean
        } else {
            StatusChanges::Changed {
                tracked: PathCount::new(changed),
                untracked: PathCount::new(0),
            }
        },
    }
}

/// The project's up-to-date row on `main`.
fn row((id, name, icon, (red, green, blue)): Project) -> anyhow::Result<BranchRowView> {
    Ok(BranchRowView {
        project: ProjectId::try_new(id.to_owned())?,
        name: name.to_owned(),
        appearance: ProjectAppearance::with_inherited_color(
            ProjectIcon::try_new(icon.to_owned())?,
            ProjectColor::from_rgb(red, green, blue),
        ),
        branch: Some("main".to_owned()),
        up_to_date: true,
        marks: Vec::new(),
        push: BranchPush::Hidden,
        box_sync: None,
        box_sync_default: false,
        box_sync_saving: false,
        notice: None,
        worktrees: Vec::new(),
    })
}

/// Eighteen projects: atlas dirty and ahead of GitHub and the other box, which is ahead of it too,
/// so the box sync holds it;
/// fern with two linked worktrees with work; harbor behind GitHub; navigator-telemetry-dashboard,
/// a long name on a long branch GitHub lacks, with changes, pushing; orbit's head detached with a
/// changed file; quill on a branch GitHub lacks; and ember just pushed, still ahead of the other
/// box. `confirming` shows Push all asking to confirm.
pub(super) fn view(confirming: bool) -> anyhow::Result<BranchesView> {
    let mut rows = PROJECTS
        .into_iter()
        .map(row)
        .collect::<anyhow::Result<Vec<_>>>()?;
    let mut look = |name: &str, change: &dyn Fn(&mut BranchRowView)| {
        if let Some(row) = rows.iter_mut().find(|row| row.name == name) {
            row.up_to_date = false;
            change(row);
        }
    };
    look("atlas", &|row| {
        row.box_sync = Some(true);
        row.marks = vec![
            BranchMark::Changes {
                tracked: 2,
                untracked: 1,
            },
            remote(RemoteLabel::GitHub, 2, 0),
            remote(other_box(), 2, 1),
            BranchMark::HeldByDivergence {
                peer: "gus".to_owned(),
                ahead: 2,
                behind: 1,
            },
        ];
        row.push = BranchPush::Offered;
    });
    look("ember", &|row| {
        row.box_sync = Some(true);
        row.marks = vec![remote(other_box(), 1, 0)];
        row.notice = Some("Pushed ember main".to_owned());
    });
    look("fern", &|row| {
        row.worktrees = vec![
            worktree("fern-0233", (2, 0), 2, 0),
            worktree("fern-0240", (1, 3), 0, 2),
        ];
    });
    look("harbor", &|row| {
        row.marks = vec![remote(RemoteLabel::GitHub, 0, 3)];
    });
    look("navigator-telemetry-dashboard", &|row| {
        row.branch = Some("spike/offline-first-sync-with-conflict-resolution".to_owned());
        row.marks = vec![
            BranchMark::Changes {
                tracked: 4,
                untracked: 2,
            },
            BranchMark::NotOnRemote(RemoteLabel::GitHub),
            BranchMark::NotOnRemote(other_box()),
        ];
        row.push = BranchPush::Pushing;
    });
    look("orbit", &|row| {
        row.branch = None;
        row.marks = vec![
            BranchMark::Detached,
            BranchMark::Changes {
                tracked: 1,
                untracked: 0,
            },
        ];
    });
    look("quill", &|row| {
        row.branch = Some("export-csv".to_owned());
        row.marks = vec![BranchMark::NotOnRemote(RemoteLabel::GitHub)];
        row.push = BranchPush::Offered;
    });
    rows.sort_by(|left, right| (left.up_to_date, &left.name).cmp(&(right.up_to_date, &right.name)));
    Ok(BranchesView {
        loaded: true,
        rows,
        push_all: if confirming {
            PushAllView::Confirming {
                pushes: vec![
                    "atlas main".to_owned(),
                    "navigator-telemetry-dashboard spike/offline-first-sync-with-conflict-resolution"
                        .to_owned(),
                    "quill export-csv".to_owned(),
                ],
                excluded: vec!["sable".to_owned()],
            }
        } else {
            PushAllView::Offered
        },
        notice: None,
    })
}
