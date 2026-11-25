//! The card that edits, creates, and deletes profiles and projects, without a toolkit.
//!
//! An existing project or profile opens on its Look page, where choosing an icon or color saves at
//! once and Undo steps back, as [`look`] describes; its Details page saves together when asked. A
//! new one has only details, and once created the card edits it. The card is the window's state
//! over its stage rather than a tab: the window shell opens and closes it, describes the profiles
//! behind it with a [`CatalogEditorContext`], and applies the [`CatalogEditorEffect`]s each
//! command returns, such as a [`CatalogEditorRequest`] to the desktop, whose
//! [`CatalogEditorReply`] comes back as a shell command. One look save and one other request run at
//! a time. A failed request keeps the details as edited.

mod card;
mod look;
mod profile_draft;
mod project_draft;
mod requests;
mod shell;
mod view;

use mimux_models::{
    Profile, ProfileId, ProjectColor, ProjectIcon, ProjectId,
    project::terminal_tab_title::ProjectTerminalTabTitle, terminal_catalog::TerminalCatalog,
};

use self::card::Card;
pub(super) use self::card::Leave;
pub use self::{
    look::{Look, ProjectLook, TakenLook},
    profile_draft::{ProfileDetailChanges, ProfileEdit},
    project_draft::{ProjectEdit, ProjectFieldErrors},
    requests::{
        CatalogEditorOutcome, CatalogEditorReply, CatalogEditorRequest, CatalogEditorRequestId,
        CatalogEditorRequestKind, TerminalLayoutChoice,
    },
    view::{
        CatalogEditorConfirmation, CatalogEditorView, ExtensionsView, LookChoices, LookView,
        NewProfileView, ProfileDetailsView, ProjectAvailability, ProjectDetailsView,
        TabTitleChoice, TextFieldView,
    },
};
use super::palette::PaletteOpening;

/// Bounds what a text field holds.
pub const FIELD_CHARS_MAX: usize = 4096;

/// What the card edits or creates.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CatalogEditorTarget {
    Project(ProjectId),
    Profile(ProfileId),
    /// A project the server adds to the profile the window shows as it creates it.
    NewProject,
    NewProfile,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogEditorPage {
    Look,
    Details,
}

/// What the user does in the card; the toolkit maps keys and clicks to these.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CatalogEditorCommand {
    ShowPage(CatalogEditorPage),
    Icon(ProjectIcon),
    Color(ProjectColor),
    /// Clears a project's own color.
    InheritColor,
    TabTitle(ProjectTerminalTabTitle),
    UndoLook,
    EditProject(ProjectEdit),
    EditProfile(ProfileEdit),
    /// Saves the details, or creates the project or profile.
    Save,
    PauseProject,
    ResumeProject,
    /// Switches the window to the edited profile.
    UseProfile,
    /// Opens the palette's editor of the profile's projects.
    EditMembers,
    /// Asks to confirm deleting the project or profile.
    Delete,
    Confirm,
    CancelConfirmation,
    /// Reads the project or profile again after that failed.
    Reload,
    /// Steps back: closes a confirmation, then the card, asking first when that discards details.
    Dismiss,
}

/// What the shell does for the card.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum CatalogEditorEffect {
    Request(CatalogEditorRequest),
    SelectProfile(ProfileId),
    /// Shows the palette, as the card gave way to it.
    ShowPalette(PaletteOpening),
    /// Shows the task picker, as the card gave way to it.
    ShowTaskPicker,
    /// Shows the waiting agent the card gave way to.
    JumpToWaitingAgent,
}

/// The profiles the card checks names and looks against, and the one the window shows.
pub(super) struct CatalogEditorContext<'a> {
    pub profiles: &'a [Profile],
    pub profile_id: Option<ProfileId>,
}

#[derive(Default)]
pub struct CatalogEditor {
    card: Option<Box<Card>>,
    request_ids: RequestIds,
    storing_at_close: bool,
}

#[derive(Default)]
struct RequestIds(u64);

impl RequestIds {
    const fn next(&mut self) -> CatalogEditorRequestId {
        self.0 = self.0.wrapping_add(1);
        CatalogEditorRequestId(self.0)
    }
}

impl CatalogEditor {
    /// Shows the card for `target`, asking first when it shows another one's unsaved details.
    pub(super) fn open(&mut self, target: CatalogEditorTarget) -> Vec<CatalogEditorEffect> {
        match &self.card {
            Some(card) if *card.target() == target => Vec::new(),
            _ => self.give_way(Leave::Open(target)),
        }
    }

    /// Gives way to what `leave` names, asking first when that discards unsaved details.
    pub(super) fn give_way(&mut self, leave: Leave) -> Vec<CatalogEditorEffect> {
        match &mut self.card {
            Some(card) if card.dirty() => {
                card.ask_to_discard(leave);
                Vec::new()
            }
            _ => self.leave(leave),
        }
    }

    pub(super) const fn is_shown(&self) -> bool {
        self.card.is_some()
    }

    pub(super) fn command(
        &mut self,
        command: CatalogEditorCommand,
        context: &CatalogEditorContext<'_>,
    ) -> Vec<CatalogEditorEffect> {
        let Some(card) = &mut self.card else {
            return Vec::new();
        };
        let step = card.command(command, context, &mut self.request_ids);
        self.apply(step)
    }

    /// Finishes the request the reply answers; a reply to an abandoned request does nothing.
    pub(super) fn reply(&mut self, reply: CatalogEditorReply) -> Vec<CatalogEditorEffect> {
        let Some(card) = &mut self.card else {
            return Vec::new();
        };
        let step = card.reply(reply, &mut self.request_ids);
        self.apply(step)
    }

    /// Follows what other clients changed.
    pub(super) fn observe(&mut self, catalog: &TerminalCatalog) {
        if let Some(card) = &mut self.card {
            card.observe(catalog);
        }
    }

    /// The desktop read its catalog again after profiles or projects changed on the server.
    pub(super) fn catalog_read(&mut self) -> Vec<CatalogEditorEffect> {
        let request = self
            .card
            .as_mut()
            .and_then(|card| card.refresh_project(&mut self.request_ids));
        request
            .map(CatalogEditorEffect::Request)
            .into_iter()
            .collect()
    }

    /// Closes the card with its window, discarding unsaved details.
    pub(super) fn abandon(&mut self) -> Vec<CatalogEditorEffect> {
        self.storing_at_close = self.card.as_ref().is_some_and(|card| card.saving_look());
        self.leave(Leave::Close)
    }

    /// Whether the desktop still stores a look chosen in the card its window closed.
    pub(super) const fn stores_look_at_close(&self) -> bool {
        self.storing_at_close
    }

    /// The desktop stopped, so it stores nothing more.
    pub(super) const fn desktop_stopped(&mut self) {
        self.storing_at_close = false;
    }

    fn apply(&mut self, step: CardStep) -> Vec<CatalogEditorEffect> {
        match step {
            CardStep::Stay => Vec::new(),
            CardStep::Request(request) => vec![CatalogEditorEffect::Request(request)],
            CardStep::SelectProfile(profile_id) => {
                vec![CatalogEditorEffect::SelectProfile(profile_id)]
            }
            CardStep::Leave(leave) => self.leave(leave),
            CardStep::Created { target, notice } => {
                let (card, request) = Card::open(target, &mut self.request_ids);
                self.card = Some(Box::new(card.with_notice(notice)));
                request
                    .map(CatalogEditorEffect::Request)
                    .into_iter()
                    .collect()
            }
        }
    }

    /// Closes the card, saving the look still waiting behind a running save, and goes on to what
    /// `leave` names. The desktop answers requests in order, so the waiting look is stored last.
    fn leave(&mut self, leave: Leave) -> Vec<CatalogEditorEffect> {
        let waiting = self
            .card
            .take()
            .and_then(|card| card.waiting_look(&mut self.request_ids));
        let mut effects: Vec<_> = waiting
            .map(CatalogEditorEffect::Request)
            .into_iter()
            .collect();
        match leave {
            Leave::Close => {}
            Leave::Palette(opening) => effects.push(CatalogEditorEffect::ShowPalette(opening)),
            Leave::TaskPicker => effects.push(CatalogEditorEffect::ShowTaskPicker),
            Leave::WaitingAgent => effects.push(CatalogEditorEffect::JumpToWaitingAgent),
            Leave::Open(target) => {
                let (card, request) = Card::open(target, &mut self.request_ids);
                self.card = Some(Box::new(card));
                effects.extend(request.map(CatalogEditorEffect::Request));
            }
        }
        effects
    }
}

/// What a command or reply leaves the editor to do.
enum CardStep {
    Stay,
    Request(CatalogEditorRequest),
    SelectProfile(ProfileId),
    Leave(Leave),
    /// The card edits what it created, showing `notice`.
    Created {
        target: CatalogEditorTarget,
        notice: String,
    },
}

impl From<Option<CatalogEditorRequest>> for CardStep {
    fn from(request: Option<CatalogEditorRequest>) -> Self {
        request.map_or(Self::Stay, Self::Request)
    }
}

fn bounded_text(text: String) -> String {
    match text.char_indices().nth(FIELD_CHARS_MAX) {
        Some((end, _)) => text[..end].to_owned(),
        None => text,
    }
}

#[cfg(test)]
mod tests;
