//! The Branches panel in the side panel slot at the window's end: a heading with Push all and the
//! close button, Push all's confirmation, a card for each project with something to see, and the
//! projects up to date as small chips beneath. A card shows the project's icon, name and branch
//! with its Push button, its status chips, and its linked worktrees as rows nested within it. Its
//! look lives here and in `branches_panel.css`.
//!
//! The panel draws a [`BranchesView`] and reports clicks as [`BranchesPanelCommand`]s.

mod box_sync;

use std::{cell::RefCell, rc::Rc};

use gtk4::prelude::*;
use gtl_models::projects::catalogue::ProjectId;
use mimux_gui::window_shell::agents::{
    BranchMark, BranchPush, BranchRowView, BranchesView, ChipTone, PushAllView, StatusChip,
    WorktreeLineView,
};
use mimux_models::ProjectIcon;

use self::box_sync::BoxSyncMenu;
use crate::{
    appearance_icon::{AppearanceIconImage, project_icon},
    overlay_layer::OverlayLayer,
    side_panel_view::SlotPanel,
    stage_card::hint_wrap::HintWrap,
};

const PROJECT_ICON_PX: i32 = 16;
const UP_TO_DATE_ICON_PX: i32 = 13;
const WORKTREE_ICON_PX: i32 = 12;
/// The catalog icon beside each linked worktree, drawn in its project's color.
const WORKTREE_ICON: &str = "git-branch";
const CHIP_SPACING_PX: i32 = 5;
const UP_TO_DATE_SPACING_PX: i32 = 5;
/// Cuts an up-to-date project's name, so one long name cannot take a line of chips alone.
const UP_TO_DATE_NAME_CHARS_MAX: i32 = 16;

/// What a click in the panel asks of the window.
#[derive(Clone, Debug)]
pub(crate) enum BranchesPanelCommand {
    /// Pushes the project's branch to GitHub.
    PushBranch(ProjectId),
    UpdateBoxSync {
        project: ProjectId,
        enabled: Option<bool>,
    },
    /// Asks what Push all would push, for the owner to confirm.
    AskPushAll,
    ConfirmPushAll,
    CancelPushAll,
    Close,
}

pub(crate) type BranchesPanelHandler = Rc<dyn Fn(BranchesPanelCommand)>;

pub(crate) struct BranchesPanel {
    root: gtk4::Box,
    summary: gtk4::Label,
    push_all: gtk4::Button,
    confirm: ConfirmCard,
    box_sync: Rc<BoxSyncMenu>,
    notice: gtk4::Label,
    placeholder: gtk4::Label,
    cards: gtk4::Box,
    up_to_date: gtk4::Box,
    up_to_date_heading: gtk4::Label,
    up_to_date_chips: HintWrap,
    handler: BranchesPanelHandler,
    drawn: RefCell<Option<BranchesView>>,
}

impl BranchesPanel {
    pub(crate) fn new(layer: &OverlayLayer, handler: BranchesPanelHandler) -> Rc<Self> {
        let summary = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .hexpand(true)
            .xalign(0.0)
            .css_classes(["side-panel-subtitle"])
            .build();
        let push_all = gtk4::Button::builder()
            .label("Push all")
            .tooltip_text(
                "Push every project's branch to GitHub, as gtl push --all does, after a look at \
                 what it pushes",
            )
            .valign(gtk4::Align::Center)
            .visible(false)
            .css_classes(["branches-push-all"])
            .build();
        let asked = handler.clone();
        push_all.connect_clicked(move |_| asked(BranchesPanelCommand::AskPushAll));
        let close = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Close")
            .focus_on_click(false)
            .css_classes(["flat", "circular", "side-panel-close"])
            .build();
        let closed = handler.clone();
        close.connect_clicked(move |_| closed(BranchesPanelCommand::Close));
        let heading = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["side-panel-heading"])
            .build();
        heading.append(
            &gtk4::Label::builder()
                .label("Branches")
                .css_classes(["side-panel-title"])
                .build(),
        );
        heading.append(&summary);
        heading.append(&push_all);
        heading.append(&close);

        let confirm = ConfirmCard::new(&handler);
        let notice = text_label("branches-notice");
        notice.set_wrap(true);
        notice.set_visible(false);
        let placeholder = text_label("branches-placeholder");
        placeholder.set_ellipsize(gtk4::pango::EllipsizeMode::None);
        placeholder.set_wrap(true);
        let cards = vertical_box(0, "branch-cards");
        let up_to_date_heading = text_label("branches-section-heading");
        let up_to_date_chips = HintWrap::new(UP_TO_DATE_SPACING_PX, UP_TO_DATE_SPACING_PX);
        up_to_date_chips.add_css_class("branch-up-to-date-chips");
        let up_to_date = vertical_box(0, "branch-up-to-date");
        up_to_date.append(&up_to_date_heading);
        up_to_date.append(&up_to_date_chips);
        let content = vertical_box(0, "branches-rows");
        content.append(&cards);
        content.append(&up_to_date);
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&content)
            .build();
        let root = vertical_box(0, "branches-panel");
        root.append(&heading);
        root.append(&confirm.root);
        root.append(&notice);
        root.append(&placeholder);
        root.append(&scroller);
        Rc::new(Self {
            root,
            summary,
            push_all,
            confirm,
            box_sync: BoxSyncMenu::new(layer, handler.clone()),
            notice,
            placeholder,
            cards,
            up_to_date,
            up_to_date_heading,
            up_to_date_chips,
            handler,
            drawn: RefCell::new(None),
        })
    }

    /// Draws `view`.
    pub(crate) fn show(&self, view: &BranchesView) {
        if self.drawn.borrow().as_ref() == Some(view) {
            return;
        }
        let needing_look = view.rows.iter().filter(|row| !row.up_to_date).count();
        self.summary
            .set_label(&match (view.rows.len(), needing_look) {
                (0, _) => String::new(),
                (total, 0) => format!("{total} up to date"),
                (total, needing) => format!("{needing} of {total} to look at"),
            });
        let placeholder = if !view.loaded {
            Some("Waiting for the git module…")
        } else if view.rows.is_empty() {
            Some(
                "No Git projects yet. Register one with `gtl project add`; see `gtl project add --help`.",
            )
        } else {
            None
        };
        show_text(&self.placeholder, placeholder);
        self.show_push_all(&view.push_all);
        show_text(&self.notice, view.notice.as_deref());
        let rows_changed = self
            .drawn
            .borrow()
            .as_ref()
            .is_none_or(|drawn| drawn.rows != view.rows);
        if rows_changed {
            self.show_rows(&view.rows);
        }
        self.drawn.replace(Some(view.clone()));
    }

    /// A card for each row with changes or a notice, and a chip for each of the rest.
    fn show_rows(&self, rows: &[BranchRowView]) {
        self.box_sync.follow(rows);
        while let Some(child) = self.cards.first_child() {
            self.cards.remove(&child);
        }
        self.up_to_date_chips.remove_all();
        let (cards, up_to_date): (Vec<_>, Vec<_>) = rows
            .iter()
            .partition(|row| !row.up_to_date || row.notice.is_some());
        for row in &cards {
            self.cards.append(&self.card(row));
        }
        for row in &up_to_date {
            let chip = up_to_date_chip(row);
            self.up_to_date_chips
                .append(&self.box_sync.button(row, Some(&chip)));
        }
        self.cards.set_visible(!cards.is_empty());
        self.up_to_date_heading
            .set_label(&format!("{} up to date", up_to_date.len()));
        self.up_to_date.set_visible(!up_to_date.is_empty());
    }

    fn show_push_all(&self, push_all: &PushAllView) {
        self.push_all
            .set_visible(matches!(push_all, PushAllView::Offered | PushAllView::Busy));
        self.push_all
            .set_sensitive(*push_all == PushAllView::Offered);
        self.push_all.set_label(if *push_all == PushAllView::Busy {
            "Pushing…"
        } else {
            "Push all"
        });
        match push_all {
            PushAllView::Confirming { pushes, excluded } => self.confirm.show(pushes, excluded),
            PushAllView::Hidden | PushAllView::Offered | PushAllView::Busy => {
                self.confirm.root.set_visible(false);
            }
        }
    }

    fn card(&self, view: &BranchRowView) -> gtk4::Box {
        let icon = AppearanceIconImage::new(PROJECT_ICON_PX);
        icon.show_project(view.appearance.icon(), view.appearance.color());
        let name = text_label("branch-project");
        name.set_label(&view.name);
        name.set_tooltip_text(Some(&format!("{} ({})", view.name, view.project)));
        let branch = text_label("branch-name");
        branch.set_hexpand(true);
        if let Some(checked_out) = &view.branch {
            branch.set_label(checked_out);
            branch.set_tooltip_text(Some(&format!("Checked out on {checked_out}")));
        }
        let top = horizontal_box(8, "branch-card-top");
        top.append(icon.widget());
        top.append(&name);
        top.append(&branch);
        top.append(&self.box_sync.button(view, None));
        if view.push != BranchPush::Hidden {
            top.append(&self.push_button(view));
        }
        let card = vertical_box(0, "branch-card");
        card.append(&top);
        let chips: Vec<StatusChip> = view.marks.iter().map(BranchMark::chip).collect();
        if !chips.is_empty() {
            let line = HintWrap::new(CHIP_SPACING_PX, CHIP_SPACING_PX);
            line.add_css_class("branch-chips");
            for chip in &chips {
                line.append(&chip_label(chip));
            }
            card.append(&line);
        }
        if !view.worktrees.is_empty() {
            card.append(&worktree_rows(view));
        }
        if let Some(notice) = &view.notice {
            let label = text_label("branch-notice");
            label.set_wrap(true);
            label.set_label(notice);
            card.append(&label);
        }
        let most_pressing = chips
            .iter()
            .map(|chip| chip.tone)
            .chain(
                view.worktrees
                    .iter()
                    .flat_map(WorktreeLineView::chips)
                    .map(|chip| chip.tone),
            )
            .min();
        if let Some(tone) = most_pressing {
            card.add_css_class(tone_class(tone));
        }
        card
    }

    fn push_button(&self, view: &BranchRowView) -> gtk4::Button {
        let push = gtk4::Button::builder()
            .label(if view.push == BranchPush::Pushing {
                "Pushing…"
            } else {
                "Push"
            })
            .sensitive(view.push == BranchPush::Offered)
            .tooltip_text(format!(
                "Push {} to GitHub",
                view.branch.as_deref().unwrap_or("this branch")
            ))
            .valign(gtk4::Align::Center)
            .css_classes(["branch-push"])
            .build();
        let handler = self.handler.clone();
        let project = view.project.clone();
        push.connect_clicked(move |_| handler(BranchesPanelCommand::PushBranch(project.clone())));
        push
    }
}

impl SlotPanel for BranchesPanel {
    fn widget(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }
}

/// Push all's confirmation: the branches it pushes as chips, the projects it leaves out, and
/// Cancel and Push.
struct ConfirmCard {
    root: gtk4::Box,
    title: gtk4::Label,
    pushes: HintWrap,
    excluded: gtk4::Label,
}

impl ConfirmCard {
    fn new(handler: &BranchesPanelHandler) -> Self {
        let title = text_label("branches-confirm-title");
        let pushes = HintWrap::new(CHIP_SPACING_PX, CHIP_SPACING_PX);
        pushes.add_css_class("branches-confirm-pushes");
        let excluded = text_label("branches-confirm-note");
        excluded.set_wrap(true);
        let cancel = gtk4::Button::builder()
            .label("Cancel")
            .css_classes(["branches-pill"])
            .build();
        let cancelled = handler.clone();
        cancel.connect_clicked(move |_| cancelled(BranchesPanelCommand::CancelPushAll));
        let confirm_push = gtk4::Button::builder()
            .label("Push")
            .css_classes(["branches-pill", "primary"])
            .build();
        let confirmed = handler.clone();
        confirm_push.connect_clicked(move |_| confirmed(BranchesPanelCommand::ConfirmPushAll));
        let buttons = horizontal_box(6, "branches-confirm-buttons");
        buttons.set_halign(gtk4::Align::End);
        buttons.append(&cancel);
        buttons.append(&confirm_push);
        let root = vertical_box(0, "branches-confirm");
        root.set_visible(false);
        root.append(&title);
        root.append(&pushes);
        root.append(&excluded);
        root.append(&buttons);
        Self {
            root,
            title,
            pushes,
            excluded,
        }
    }

    fn show(&self, pushes: &[String], excluded: &[String]) {
        self.title.set_label(&match pushes.len() {
            1 => "Push 1 branch to GitHub?".to_owned(),
            count => format!("Push {count} branches to GitHub?"),
        });
        self.pushes.remove_all();
        for push in pushes {
            self.pushes.append(&chip_label(&StatusChip {
                tone: ChipTone::Ahead,
                label: push.clone(),
                tooltip: format!("Pushes {push} to GitHub"),
            }));
        }
        let excluded = (!excluded.is_empty()).then(|| {
            format!(
                "Leaves out {}, as push-all exclusions say",
                excluded.join(", ")
            )
        });
        show_text(&self.excluded, excluded.as_deref());
        self.root.set_visible(true);
    }
}

/// The row's linked worktrees, one line each nested within its card: the worktree's branch in
/// its project's color and its chips.
fn worktree_rows(view: &BranchRowView) -> gtk4::Box {
    let icon = ProjectIcon::try_new(WORKTREE_ICON.to_owned()).ok();
    let rows = vertical_box(1, "branch-worktrees");
    for worktree in &view.worktrees {
        let line = horizontal_box(6, "branch-worktree");
        line.set_tooltip_text(Some(&format!(
            "A linked worktree on {}, compared with {} and its upstream",
            worktree.branch, worktree.base
        )));
        if let Some(icon) = &icon {
            let image = project_icon(icon, view.appearance.color(), WORKTREE_ICON_PX);
            image.add_css_class("branch-worktree-icon");
            line.append(&image);
        }
        let name = text_label("branch-worktree-name");
        name.set_label(&worktree.branch);
        name.set_hexpand(true);
        line.append(&name);
        for chip in worktree.chips() {
            let label = chip_label(&chip);
            label.add_css_class("small");
            line.append(&label);
        }
        rows.append(&line);
    }
    rows
}

/// An up-to-date project as a small chip of its icon and name.
fn up_to_date_chip(view: &BranchRowView) -> gtk4::Box {
    let chip = horizontal_box(5, "branch-up-to-date-content");
    chip.append(&project_icon(
        view.appearance.icon(),
        view.appearance.color(),
        UP_TO_DATE_ICON_PX,
    ));
    let name = text_label("branch-up-to-date-name");
    name.set_label(&view.name);
    name.set_max_width_chars(UP_TO_DATE_NAME_CHARS_MAX);
    chip.append(&name);
    chip
}

fn chip_label(chip: &StatusChip) -> gtk4::Label {
    gtk4::Label::builder()
        .label(&chip.label)
        .tooltip_text(&chip.tooltip)
        .valign(gtk4::Align::Center)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branch-chip", tone_class(chip.tone)])
        .build()
}

const fn tone_class(tone: ChipTone) -> &'static str {
    match tone {
        ChipTone::Problem => "tone-problem",
        ChipTone::Changes => "tone-changes",
        ChipTone::Behind => "tone-behind",
        ChipTone::Ahead => "tone-ahead",
        ChipTone::Absent => "tone-absent",
    }
}

fn vertical_box(spacing: i32, class: &str) -> gtk4::Box {
    gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(spacing)
        .css_classes([class])
        .build()
}

fn horizontal_box(spacing: i32, class: &str) -> gtk4::Box {
    gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(spacing)
        .css_classes([class])
        .build()
}

/// A line of text, cut short with an ellipsis where the panel ends.
fn text_label(class: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .xalign(0.0)
        .css_classes([class])
        .build()
}

/// Shows `text` on `label`, or hides the label without it.
fn show_text(label: &gtk4::Label, text: Option<&str>) {
    label.set_label(text.unwrap_or_default());
    label.set_visible(text.is_some());
}
