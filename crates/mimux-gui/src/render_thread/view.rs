//! What the main thread asks the render thread to draw: a [`RenderView`], the whole state a frame
//! draws from. The main thread edits it in place and the render thread takes a copy when it
//! wakes, so of several changes between two of its wakes only the newest reaches it.

use std::{collections::HashSet, num::NonZeroU32, sync::Arc, time::Instant};

use mimux_gui::tab_terminal::FrameSlot;
use mimux_terminal_engine::{CellPixelSize, SurfaceLayout};
use mimux_terminal_renderer::{
    cells::Preedit,
    font::ContentScale,
    opengl::{GLASS_PANES_MAX, GlassPane},
    shadertoy::cursor_motion::CursorMotion,
};
use tokio::sync::watch;

use super::frames::FrameHandoff;
use crate::{
    frame_probe::FrameProbe,
    glass_look::{BandGlass, ColumnGlass, PanelGlass},
    shader_animation::ShaderPower,
    shader_workshop::ShaderLinker,
    surface_layout::{StartColumn, SurfaceMetrics, SurfacePixels, surface_layout_below},
    terminal_config::TerminalConfig,
};

/// Counts the changes to what a frame covers and where its glass lies: the canvas's pixels, the
/// column and band over it, the glass beneath them and the panes over the stage, and the shown
/// tab. Each frame carries the generation it was drawn at, so the main thread can wait for a frame
/// of the geometry its widgets show.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct GeometryGeneration(u64);

impl GeometryGeneration {
    #[must_use]
    pub(crate) const fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }
}

/// Counts the main thread's changes to the font: its scale, its size, and the configuration.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct FontRevision(u64);

impl FontRevision {
    #[must_use]
    pub(crate) const fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }
}

/// The font the render thread opens: the configuration's faces at `scale`, at the size a binding
/// chose or else the configured one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FontRequest {
    pub(crate) revision: FontRevision,
    pub(crate) scale: ContentScale,
    /// The size in points a font size binding chose, which a reloaded configuration keeps.
    pub(crate) adjusted_points: Option<f32>,
}

/// The tab the canvas shows and how its terminal publishes frames.
pub(crate) struct ShownTab<Id> {
    pub(crate) id: Id,
    pub(crate) slot: FrameSlot,
    pub(crate) updates: watch::Receiver<()>,
}

impl<Id: Copy> Clone for ShownTab<Id> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            slot: self.slot.clone(),
            updates: self.updates.clone(),
        }
    }
}

/// The glass beneath the overlay layer's panel and each card over the stage, which blur in their
/// own panes after the top band's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PanesGlass {
    pub(crate) panel: Option<PanelGlass>,
    pub(crate) palette: Option<PanelGlass>,
    pub(crate) task_picker: Option<PanelGlass>,
    pub(crate) catalog_editor: Option<PanelGlass>,
    pub(crate) shader_strip: Option<PanelGlass>,
}

impl PanesGlass {
    /// The panes on a surface of `pixels`: `band`'s, then the panel's and each card's.
    pub(crate) fn panes(
        self,
        band: Option<BandGlass>,
        pixels: SurfacePixels,
    ) -> [Option<GlassPane>; GLASS_PANES_MAX] {
        let [panel, palette, task_picker, catalog_editor, shader_strip] = [
            self.panel,
            self.palette,
            self.task_picker,
            self.catalog_editor,
            self.shader_strip,
        ]
        .map(|glass| glass.map(|glass| glass.pane(pixels)));
        [
            band.map(|band| band.pane(pixels)),
            panel,
            palette,
            task_picker,
            catalog_editor,
            shader_strip,
        ]
    }
}

/// Everything a frame draws from.
pub(crate) struct RenderView<Id> {
    pub(crate) config: Arc<TerminalConfig>,
    pub(crate) font: FontRequest,
    /// The pixels the canvas covers; `None` before it lies on a surface.
    pub(crate) pixels: Option<SurfacePixels>,
    pub(crate) generation: GeometryGeneration,
    /// When the main thread started the current generation.
    pub(crate) generation_changed: Instant,
    /// The column over the canvas's start edge that every grid lies beside.
    pub(crate) start_column: StartColumn,
    /// The band over the canvas's top edge that every grid lies below, whose picture blurs.
    pub(crate) top_band: Option<BandGlass>,
    /// The glass beneath the column, whose picture blurs.
    pub(crate) glass: Option<ColumnGlass>,
    pub(crate) panes_glass: PanesGlass,
    /// Whether the canvas has the keyboard in an active window.
    pub(crate) focused: bool,
    /// Whether the keyboard is within a widget beside the terminal, which counts as the
    /// terminal's focus for animating custom shaders.
    pub(crate) focus_beside: bool,
    /// Moves the cursor custom shaders read while a shader preview asks for motion.
    pub(crate) cursor_motion: Option<CursorMotion>,
    /// Text an input method is composing at the cursor.
    pub(crate) preedit: Option<Preedit>,
    pub(crate) shown: Option<ShownTab<Id>>,
    /// The tabs whose cells the render thread keeps; it releases the others'.
    pub(crate) listed_tabs: Arc<HashSet<Id>>,
    /// Whether the window shows the canvas; a hidden canvas draws nothing.
    pub(crate) visible: bool,
    /// The refresh of the monitor showing the canvas, which paces animated custom shaders.
    pub(crate) refresh_millihertz: Option<NonZeroU32>,
    pub(crate) shader_power: ShaderPower,
    pub(crate) handoff: FrameHandoff,
    /// Links new custom shaders' programs, while the window has a shader workshop.
    pub(crate) workshop: Option<ShaderLinker>,
    pub(crate) probe: Option<Arc<dyn FrameProbe>>,
}

impl<Id: Copy> Clone for RenderView<Id> {
    fn clone(&self) -> Self {
        Self {
            config: Arc::clone(&self.config),
            font: self.font,
            pixels: self.pixels,
            generation: self.generation,
            generation_changed: self.generation_changed,
            start_column: self.start_column,
            top_band: self.top_band,
            glass: self.glass,
            panes_glass: self.panes_glass,
            focused: self.focused,
            focus_beside: self.focus_beside,
            cursor_motion: self.cursor_motion,
            preedit: self.preedit.clone(),
            shown: self.shown.clone(),
            listed_tabs: Arc::clone(&self.listed_tabs),
            visible: self.visible,
            refresh_millihertz: self.refresh_millihertz,
            shader_power: self.shader_power,
            handoff: self.handoff,
            workshop: self.workshop.clone(),
            probe: self.probe.clone(),
        }
    }
}

impl<Id> RenderView<Id> {
    /// Starts a new geometry generation, which the main thread's next snapshot may wait for a
    /// frame of.
    pub(crate) fn change_generation(&mut self) {
        self.generation = self.generation.next();
        self.generation_changed = Instant::now();
    }

    /// The layout of a surface of `pixels` whose font measures `cell` at `scale`, beside the
    /// start column and below the top band.
    pub(crate) fn grid_layout(
        &self,
        cell: CellPixelSize,
        scale: ContentScale,
        pixels: SurfacePixels,
    ) -> SurfaceLayout {
        let width = self
            .start_column
            .width_beside(pixels.scale.logical_floor(pixels.width));
        let metrics = SurfaceMetrics {
            inset_left: pixels.physical_edge_x(f64::from(width)),
            ..self.config.surface_metrics(cell, scale)
        };
        let band_inset = self.top_band.map_or(0, |band| band.inset(pixels));
        surface_layout_below(pixels, metrics, band_inset)
    }

    /// A view of `config` before the canvas lies on a surface, showing no tab.
    pub(crate) fn new(config: TerminalConfig, handoff: FrameHandoff) -> Self {
        let scale = config.initial_scale();
        Self {
            config: Arc::new(config),
            font: FontRequest {
                revision: FontRevision::default(),
                scale,
                adjusted_points: None,
            },
            pixels: None,
            generation: GeometryGeneration::default(),
            generation_changed: Instant::now(),
            start_column: StartColumn::default(),
            top_band: None,
            glass: None,
            panes_glass: PanesGlass::default(),
            focused: false,
            focus_beside: false,
            cursor_motion: None,
            preedit: None,
            shown: None,
            listed_tabs: Arc::default(),
            visible: false,
            refresh_millihertz: None,
            shader_power: ShaderPower::Normal,
            handoff,
            workshop: None,
            probe: None,
        }
    }
}
