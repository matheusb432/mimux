//! The stage that holds the terminal beneath the cards over it, the window's overlay layer, and the
//! glass the terminal blurs beneath the cards, the overlay layer's panels, the Agents column, and
//! the top bar.

use std::rc::{Rc, Weak};

use gtk4::{glib, prelude::*};

use super::{
    SessionWindow, agents_chrome::AgentsChrome, catalog_editor::catalog_editor_handlers,
    weak_handler,
};
use crate::{
    agents_column::ColumnChange,
    appearance_panel_widget::ShaderStrip,
    catalog_editor_view::CatalogEditorOverlay,
    content_area::ContentArea,
    glass_look::{self, BandGlass, ColumnGlass, GlassLook},
    host_edge::HostEdgeBand,
    overlay_layer::{OverlayLayer, PanelBackdrop},
    session_palette::SessionPalette,
    stage_card_glass::{CardBackdrop, StageCardGlass},
    task_picker_view::TaskPickerOverlay,
    upload_feedback::DropCard,
};

impl SessionWindow {
    /// Follows the Agents column: the terminal's grid keeps beside it, laid out again only when
    /// that moved, its glass follows it at once, and focus within it keeps the shader moving.
    /// A resize that ended is remembered.
    pub(super) fn column_changed(&self, change: ColumnChange) {
        let Some(AgentsChrome { column, .. }) = &self.agents else {
            return;
        };
        self.content
            .set_glass(column.glass().map(|(covered, strength)| ColumnGlass {
                column: covered,
                look: GlassLook::SMOKED,
                strength,
            }));
        self.content
            .set_focus_beside(column.has_focus() && self.window.is_active());
        self.layer.refresh_backdrop();
        self.shader_strip
            .set_start_inset(column.glass().map_or(0, |(covered, _)| covered.width));
        self.refresh_card_glass();
        if self.content.set_start_column(column.inset()) {
            self.relayout();
        }
        if change == ColumnChange::Resized {
            self.save_window_state();
        }
    }

    /// Follows the top bar's height: the terminal's grid, the cards over it, and the side panel
    /// slot keep below the bar, laid out again only when the grid moved, and the terminal blurs
    /// its picture beneath the bar. The [frame](super::Frame::keep_stage_below) keeps an Agents
    /// column below the bar itself.
    pub(super) fn top_bar_changed(&self, height: u32) {
        self.slot.set_top_inset(height);
        let band = BandGlass {
            height,
            look: GlassLook::SMOKED,
        };
        if self.content.set_top_band(Some(band)) {
            self.relayout();
        }
        self.layer.refresh_backdrop();
        self.refresh_card_glass();
    }

    /// Blurs the terminal beneath the overlay layer's panel while only the terminal lies beneath
    /// it, and only while the terminal blurs at all; returns whether it does, so the panel draws
    /// its tint for glass.
    fn show_panel_glass(&self, backdrop: Option<PanelBackdrop>) -> bool {
        let glass = backdrop
            .filter(|_| self.content.blurs_glass())
            .and_then(|backdrop| {
                glass_look::panel_glass(&self.layer, self.content.terminal_widget(), backdrop)
            });
        self.content.set_panel_glass(glass);
        glass.is_some()
    }

    /// Blurs the terminal beneath a card over the stage while only the terminal lies beneath it,
    /// and only while the terminal blurs at all; returns whether it does, so the card draws its
    /// tint for glass.
    fn show_card_glass(&self, glass: &StageCardGlass, backdrop: Option<CardBackdrop>) -> bool {
        let pane = backdrop
            .filter(|_| self.content.blurs_glass())
            .and_then(|backdrop| {
                glass_look::card_glass(glass, self.content.terminal_widget(), backdrop)
            });
        self.content.set_card_glass(glass.card_kind(), pane);
        pane.is_some()
    }

    /// Asks the open cards over the stage where their glass goes again.
    pub(super) fn refresh_card_glass(&self) {
        if self.palette.is_open() {
            self.palette.glass().refresh();
        }
        if self.shader_strip.is_open() {
            self.shader_strip.glass().refresh();
        }
        if self.task_picker.is_open() {
            self.task_picker.glass().refresh();
        }
        if self.catalog_editor.is_open() {
            self.catalog_editor.glass().refresh();
        }
    }
}

/// The cards over the stage that stay above the status cards the content area adds per tab, and
/// above the quake's session list.
pub(super) struct StageCards {
    pub(super) drop_card: DropCard,
    pub(super) palette: Rc<SessionPalette>,
    pub(super) task_picker: Rc<TaskPickerOverlay>,
    pub(super) catalog_editor: Rc<CatalogEditorOverlay>,
    pub(super) shader_strip: Rc<ShaderStrip>,
}

/// Adds the Appearance panel's shader strip, the drop card, the palette, the task picker, and the
/// catalog editor over `stage`, in that order, the window blurring the terminal beneath the strip
/// and the cards. The editor's choices open on `layer`.
pub(super) fn stage_cards(
    session: &Weak<SessionWindow>,
    stage: &gtk4::Overlay,
    layer: &OverlayLayer,
) -> StageCards {
    let cards = StageCards {
        drop_card: DropCard::new(),
        palette: SessionPalette::new(
            Rc::new(weak_handler(session, SessionWindow::palette_command)),
            glib::host_name().to_string(),
        ),
        task_picker: TaskPickerOverlay::new(Rc::new(weak_handler(
            session,
            SessionWindow::task_picker_command,
        ))),
        catalog_editor: CatalogEditorOverlay::new(layer, catalog_editor_handlers(session)),
        shader_strip: ShaderStrip::new(),
    };
    stage.add_overlay(cards.shader_strip.widget());
    stage.add_overlay(cards.drop_card.widget());
    stage.add_overlay(cards.palette.widget());
    stage.add_overlay(cards.task_picker.widget());
    stage.add_overlay(cards.catalog_editor.widget());
    for glass in [
        cards.shader_strip.glass(),
        cards.palette.glass(),
        cards.task_picker.glass(),
        cards.catalog_editor.glass(),
    ] {
        glass.follow_backdrop(stage, card_backdrop_handler(session.clone()));
    }
    cards
}

/// The stage that holds `content` beneath the cards and panels over the terminal, the window's
/// overlay layer, whose panels keep the pointer from the terminal and blur it beneath them, and
/// the host edge over the window's start edge.
pub(super) fn stage_and_layer(
    session: &Weak<SessionWindow>,
    content: &ContentArea,
) -> (gtk4::Overlay, OverlayLayer, HostEdgeBand) {
    let stage = gtk4::Overlay::builder().child(content.widget()).build();
    let layer = OverlayLayer::new();
    layer.guard(content.terminal_widget());
    layer.follow_backdrop(panel_backdrop_handler(session.clone()));
    // Added before the chrome makes any panel, the band lies beneath the layer's panels and over
    // the whole of the window's content, its tab row included.
    let host_edge = HostEdgeBand::new();
    layer.widget().add_overlay(host_edge.widget());
    (stage, layer, host_edge)
}

/// Blurs the terminal beneath the overlay layer's panel.
fn panel_backdrop_handler(
    session: Weak<SessionWindow>,
) -> impl Fn(&OverlayLayer, Option<PanelBackdrop>) -> bool + 'static {
    move |_, backdrop| {
        session
            .upgrade()
            .is_some_and(|session| session.show_panel_glass(backdrop))
    }
}

/// Blurs the terminal beneath a card over the stage.
fn card_backdrop_handler(
    session: Weak<SessionWindow>,
) -> impl Fn(&StageCardGlass, Option<CardBackdrop>) -> bool + 'static {
    move |glass, backdrop| {
        session
            .upgrade()
            .is_some_and(|session| session.show_card_glass(glass, backdrop))
    }
}
