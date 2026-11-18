//! The sidebar's Branches zone, below the agents' zones: a heading that counts the projects with
//! something to see and opens or folds them, with Push all beside it, its confirmation, and one
//! row per project with its branch's marks, a Push button, and its agents' worktree branches
//! beneath, then how many projects are up to date.

use std::{cell::RefCell, rc::Rc};

use gtk4::prelude::*;
use mimux_gui::window_shell::agents::{BranchPush, BranchRowView, BranchesView, PushAllView};

use super::{
    AgentsPanelCommand, AgentsPanelHandler, PROJECT_ICON_PX, ROW_MOTION_DURATION, duration_ms,
    line_label, notice_label, show_text,
};
use crate::project_icon::ProjectIconImage;

pub(super) struct BranchesZone {
    pub(super) root: gtk4::Box,
    disclosure: gtk4::Image,
    heading: gtk4::Label,
    push_all: gtk4::Button,
    confirm: gtk4::Box,
    confirm_text: gtk4::Label,
    notice: gtk4::Label,
    revealer: gtk4::Revealer,
    rows: gtk4::Box,
    up_to_date: gtk4::Label,
    handler: AgentsPanelHandler,
    drawn: RefCell<Option<BranchesView>>,
}

/// Push all's confirmation: what it pushes and leaves out, with Cancel and Push.
fn confirm_card(handler: &AgentsPanelHandler) -> (gtk4::Box, gtk4::Label) {
    let confirm_text = gtk4::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["branches-confirm-text"])
        .build();
    let confirm_push = gtk4::Button::builder()
        .label("Push")
        .css_classes(["suggested-action", "branches-confirm-push"])
        .build();
    let confirmed = handler.clone();
    confirm_push.connect_clicked(move |_| confirmed(AgentsPanelCommand::ConfirmPushAll));
    let cancel = gtk4::Button::builder()
        .label("Cancel")
        .css_classes(["flat"])
        .build();
    let cancelled = handler.clone();
    cancel.connect_clicked(move |_| cancelled(AgentsPanelCommand::CancelPushAll));
    let confirm_buttons = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk4::Align::End)
        .build();
    confirm_buttons.append(&cancel);
    confirm_buttons.append(&confirm_push);
    let confirm = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(8)
        .visible(false)
        .css_classes(["branches-confirm"])
        .build();
    confirm.append(&confirm_text);
    confirm.append(&confirm_buttons);
    (confirm, confirm_text)
}

impl BranchesZone {
    pub(super) fn new(handler: &AgentsPanelHandler) -> Rc<Self> {
        let disclosure = gtk4::Image::builder()
            .icon_name("pan-down-symbolic")
            .pixel_size(12)
            .css_classes(["agents-closed-disclosure"])
            .build();
        let heading = gtk4::Label::new(None);
        let line = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(5)
            .build();
        line.append(&disclosure);
        line.append(&heading);
        let toggle = gtk4::Button::builder()
            .child(&line)
            .halign(gtk4::Align::Start)
            .hexpand(true)
            .css_classes(["flat", "agents-zone-heading", "agents-closed-toggle"])
            .build();
        let toggled = handler.clone();
        toggle.connect_clicked(move |_| toggled(AgentsPanelCommand::ToggleBranches));
        let push_all = gtk4::Button::builder()
            .label("Push all")
            .tooltip_text("Push every project's branch to GitHub, as gtl push does, after a look at what it pushes")
            .valign(gtk4::Align::Center)
            .css_classes(["flat", "branches-push-all"])
            .build();
        let asked = handler.clone();
        push_all.connect_clicked(move |_| asked(AgentsPanelCommand::AskPushAll));
        let heading_line = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .build();
        heading_line.append(&toggle);
        heading_line.append(&push_all);

        let (confirm, confirm_text) = confirm_card(handler);

        let notice = notice_label();
        notice.add_css_class("branches-notice");
        let rows = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["agents-zone-rows"])
            .build();
        let up_to_date = gtk4::Label::builder()
            .xalign(0.0)
            .css_classes(["branches-up-to-date"])
            .build();
        let body = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        body.append(&rows);
        body.append(&up_to_date);
        let revealer = gtk4::Revealer::builder()
            .child(&body)
            .reveal_child(true)
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(duration_ms(ROW_MOTION_DURATION))
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .visible(false)
            .css_classes(["agents-zone", "agents-zone-branches"])
            .build();
        root.append(&heading_line);
        root.append(&confirm);
        root.append(&notice);
        root.append(&revealer);
        Rc::new(Self {
            root,
            disclosure,
            heading,
            push_all,
            confirm,
            confirm_text,
            notice,
            revealer,
            rows,
            up_to_date,
            handler: handler.clone(),
            drawn: RefCell::new(None),
        })
    }

    pub(super) fn show(&self, view: &BranchesView) {
        if self.drawn.borrow().as_ref() == Some(view) {
            return;
        }
        self.root.set_visible(view.shown);
        self.heading
            .set_label(&format!("Branches ({})", view.rows.len()));
        self.disclosure.set_icon_name(Some(if view.open {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        }));
        if self.revealer.reveals_child() != view.open {
            self.revealer.set_reveal_child(view.open);
        }
        self.push_all.set_visible(matches!(
            view.push_all,
            PushAllView::Offered | PushAllView::Busy
        ));
        self.push_all
            .set_sensitive(view.push_all == PushAllView::Offered);
        self.push_all
            .set_label(if view.push_all == PushAllView::Busy {
                "Pushing…"
            } else {
                "Push all"
            });
        match &view.push_all {
            PushAllView::Confirming { pushes, excluded } => {
                let pushes = format!("Push to GitHub: {}", pushes.join(", "));
                let text = if excluded.is_empty() {
                    pushes
                } else {
                    format!(
                        "{pushes}\nLeaves out, as push-all exclusions say: {}",
                        excluded.join(", ")
                    )
                };
                self.confirm_text.set_label(&text);
                self.confirm.set_visible(true);
            }
            _ => self.confirm.set_visible(false),
        }
        show_text(&self.notice, view.notice.as_deref());
        let rows_changed = self
            .drawn
            .borrow()
            .as_ref()
            .is_none_or(|drawn| drawn.rows != view.rows);
        if rows_changed {
            while let Some(child) = self.rows.first_child() {
                self.rows.remove(&child);
            }
            for row in &view.rows {
                self.rows.append(&self.row(row));
            }
        }
        self.up_to_date.set_visible(view.up_to_date > 0);
        self.up_to_date.set_label(&match view.up_to_date {
            1 => "1 more up to date".to_owned(),
            count if view.rows.is_empty() => format!("All {count} up to date"),
            count => format!("{count} more up to date"),
        });
        self.drawn.replace(Some(view.clone()));
    }

    fn row(&self, view: &BranchRowView) -> gtk4::Box {
        let icon = ProjectIconImage::new(PROJECT_ICON_PX);
        icon.show(view.appearance.icon(), view.appearance.color());
        icon.widget().set_valign(gtk4::Align::Center);
        let name = line_label("agent-session");
        name.set_label(&view.name);
        name.set_tooltip_text(Some(&format!("{} ({})", view.name, view.project)));
        let branch = line_label("branch-name");
        branch.set_label(&view.branch);
        branch.set_hexpand(true);
        let top = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(7)
            .build();
        top.append(icon.widget());
        top.append(&name);
        top.append(&branch);
        if view.push != BranchPush::Hidden {
            let push = gtk4::Button::builder()
                .label(if view.push == BranchPush::Pushing {
                    "Pushing…"
                } else {
                    "Push"
                })
                .sensitive(view.push == BranchPush::Offered)
                .tooltip_text(format!("Push {} to GitHub", view.branch))
                .valign(gtk4::Align::Center)
                .css_classes(["flat", "branch-push"])
                .build();
            let handler = self.handler.clone();
            let project = view.project.clone();
            push.connect_clicked(move |_| handler(AgentsPanelCommand::PushBranch(project.clone())));
            top.append(&push);
        }
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(3)
            .css_classes(["agent-row", "branch-row"])
            .build();
        root.append(&top);
        if !view.marks.is_empty() {
            let marks = gtk4::FlowBox::builder()
                .selection_mode(gtk4::SelectionMode::None)
                .column_spacing(8)
                .row_spacing(2)
                .max_children_per_line(8)
                .css_classes(["branch-marks"])
                .build();
            for mark in &view.marks {
                marks.insert(
                    &gtk4::Label::builder()
                        .label(mark.label())
                        .tooltip_text(mark.tooltip())
                        .css_classes(["branch-mark"])
                        .build(),
                    -1,
                );
            }
            root.append(&marks);
        }
        for worktree in &view.worktrees {
            let line = gtk4::Label::builder()
                .label(format!("└ {}  {}", worktree.branch, worktree.detail()))
                .tooltip_text(format!(
                    "An agent's worktree on {}, compared with {}",
                    worktree.branch, worktree.comparison
                ))
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .css_classes(["branch-worktree"])
                .build();
            root.append(&line);
        }
        if let Some(notice) = &view.notice {
            let label = notice_label();
            label.add_css_class("agent-notice");
            show_text(&label, Some(notice));
            root.append(&label);
        }
        root
    }
}
