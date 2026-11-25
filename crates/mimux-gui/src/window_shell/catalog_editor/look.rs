//! The look a card edits, which each choice saves at once: the card shows the choice before the
//! server confirms it, one save runs at a time with the newest choice waiting behind it, and the
//! looks chosen since the card opened stay for Undo.

use mimux_models::{
    ProjectAppearance, ProjectColor, ProjectIcon,
    profiles::{appearance::ProfileAppearance, update::ObservedChange},
    project::terminal_tab_title::ProjectTerminalTabTitle,
};

use super::CatalogEditorRequestId;

/// Bounds the looks Undo steps back through, the shown one included.
const LOOKS_MAX: usize = 33;

/// What a project's appearance sets together, without the color it inherits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectLook {
    pub icon: ProjectIcon,
    pub color_override: Option<ProjectColor>,
    pub tab_title: ProjectTerminalTabTitle,
}

impl ProjectLook {
    #[must_use]
    pub fn appearance(&self, inherited: ProjectColor) -> ProjectAppearance {
        self.color_override
            .map_or_else(
                || ProjectAppearance::with_inherited_color(self.icon.clone(), inherited),
                |color| ProjectAppearance::with_color_override(self.icon.clone(), color),
            )
            .with_terminal_tab_title(self.tab_title)
    }
}

impl From<&ProjectAppearance> for ProjectLook {
    fn from(appearance: &ProjectAppearance) -> Self {
        Self {
            icon: appearance.icon().clone(),
            color_override: appearance.color_override(),
            tab_title: appearance.terminal_tab_title(),
        }
    }
}

/// A look whose parts different clients can change.
pub trait Look: Clone + Eq {
    /// This look with each part it shares with `from` taken from `onto`, so it keeps only what it
    /// changed since `from`.
    #[must_use]
    fn rebased(&self, from: &Self, onto: &Self) -> Self;
}

impl Look for ProjectLook {
    fn rebased(&self, from: &Self, onto: &Self) -> Self {
        Self {
            icon: rebased_part(&self.icon, &from.icon, &onto.icon),
            color_override: rebased_part(
                &self.color_override,
                &from.color_override,
                &onto.color_override,
            ),
            tab_title: rebased_part(&self.tab_title, &from.tab_title, &onto.tab_title),
        }
    }
}

impl Look for ProfileAppearance {
    fn rebased(&self, from: &Self, onto: &Self) -> Self {
        Self::new(
            rebased_part(&self.icon(), &from.icon(), &onto.icon()),
            rebased_part(&self.color(), &from.color(), &onto.color()),
        )
    }
}

fn rebased_part<T: Clone + Eq>(part: &T, from: &T, onto: &T) -> T {
    if part == from { onto } else { part }.clone()
}

/// The profile using a look another profile would choose.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TakenLook {
    pub look: ProfileAppearance,
    pub profile_name: String,
}

impl TakenLook {
    pub(super) fn refusal(&self) -> String {
        format!(
            "{} already uses this icon in this color.",
            self.profile_name
        )
    }
}

pub(super) struct LookSaves<L> {
    /// What the server last held.
    saved: L,
    /// The looks chosen since the card opened, the first one included; never empty.
    chosen: Vec<L>,
    shown: usize,
    in_flight: Option<LookInFlight<L>>,
}

struct LookInFlight<L> {
    id: CatalogEditorRequestId,
    look: L,
}

impl<L: Look> LookSaves<L> {
    pub(super) fn new(saved: L) -> Self {
        Self {
            chosen: vec![saved.clone()],
            saved,
            shown: 0,
            in_flight: None,
        }
    }

    pub(super) fn shown(&self) -> &L {
        self.chosen.get(self.shown).unwrap_or(&self.saved)
    }

    pub(super) fn saving(&self) -> bool {
        self.in_flight.is_some()
    }

    pub(super) fn awaits(&self, id: CatalogEditorRequestId) -> bool {
        self.in_flight.as_ref().is_some_and(|save| save.id == id)
    }

    pub(super) fn choose(&mut self, look: L) {
        if look == *self.shown() {
            return;
        }
        self.chosen.truncate(self.shown + 1);
        self.chosen.push(look);
        if self.chosen.len() > LOOKS_MAX {
            self.chosen.remove(0);
        }
        self.shown = self.chosen.len() - 1;
    }

    /// The look Undo shows.
    pub(super) fn undone(&self) -> Option<&L> {
        self.chosen.get(self.shown.checked_sub(1)?)
    }

    pub(super) const fn undo(&mut self) {
        self.shown = self.shown.saturating_sub(1);
    }

    /// Starts saving the shown look under `id` when it differs from the saved one and no save
    /// runs; the newest choice waits for a running save's answer.
    pub(super) fn start(&mut self, id: CatalogEditorRequestId) -> Option<ObservedChange<L>> {
        if self.in_flight.is_some() || *self.shown() == self.saved {
            return None;
        }
        let look = self.shown().clone();
        self.in_flight = Some(LookInFlight {
            id,
            look: look.clone(),
        });
        Some(ObservedChange {
            observed: self.saved.clone(),
            replacement: look,
        })
    }

    /// The choice waiting behind the running save, against the look that save stores, for a card
    /// that closes before the answer.
    pub(super) fn waiting(&self) -> Option<ObservedChange<L>> {
        let save = self.in_flight.as_ref()?;
        (*self.shown() != save.look).then(|| ObservedChange {
            observed: save.look.clone(),
            replacement: self.shown().clone(),
        })
    }

    /// What the server last held, as far as the card knows.
    pub(super) const fn saved(&self) -> &L {
        &self.saved
    }

    /// The running save stored `saved`.
    pub(super) fn finish(&mut self, saved: L) {
        if let Some(save) = self.in_flight.take() {
            self.rebase(&save.look, saved);
        }
    }

    /// The running save failed; returns whether the card went back to the saved look, rather
    /// than keeping a newer choice.
    pub(super) fn fail(&mut self) -> bool {
        let Some(save) = self.in_flight.take() else {
            return false;
        };
        if *self.shown() != save.look {
            if let Some(refused) = self.chosen[..self.shown]
                .iter()
                .rposition(|look| *look == save.look)
                && *self.shown() != self.saved
            {
                self.chosen.remove(refused);
                self.shown -= 1;
            }
            return false;
        }
        self.show_saved();
        true
    }

    /// The running save met another client's change, which the card shows instead of every choice
    /// since the last saved look.
    pub(super) fn conflict(&mut self, saved: L) {
        self.in_flight = None;
        self.show_saved();
        self.take(saved);
    }

    /// Takes another client's look, unless a save runs, whose answer says what is stored.
    pub(super) fn observe(&mut self, saved: L) {
        if self.in_flight.is_some() || saved == self.saved {
            return;
        }
        self.take(saved);
    }

    /// Shows another client's look in place of the shown one and every look undone.
    fn take(&mut self, saved: L) {
        self.chosen.truncate(self.shown + 1);
        let from = self.saved.clone();
        self.rebase(&from, saved);
    }

    fn show_saved(&mut self) {
        let nearest = (0..self.chosen.len())
            .filter(|index| self.chosen[*index] == self.saved)
            .min_by_key(|index| index.abs_diff(self.shown));
        if let Some(index) = nearest {
            self.shown = index;
            return;
        }
        if let Some(shown) = self.chosen.get_mut(self.shown) {
            shown.clone_from(&self.saved);
        }
        self.drop_repeats();
    }

    /// The server holds `saved` in place of `from`, so Undo keeps what another client changed.
    fn rebase(&mut self, from: &L, saved: L) {
        for look in &mut self.chosen {
            *look = look.rebased(from, &saved);
        }
        self.saved = saved;
        self.drop_repeats();
    }

    /// Drops each look equal to the one before it, so every Undo changes the look.
    fn drop_repeats(&mut self) {
        let repeats_until_shown = self.chosen[..=self.shown]
            .windows(2)
            .filter(|pair| pair[0] == pair[1])
            .count();
        self.shown -= repeats_until_shown;
        self.chosen.dedup();
    }
}
