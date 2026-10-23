//! Text selection with the pointer: single-click drags by cell, double clicks select and drag by
//! word, and triple clicks by line, through libghostty-vt's port of Ghostty's selection gestures.
//!
//! The gesture tracks its anchor cell in the terminal, so output and scrolling between events
//! keep the anchor on its text. Each call installs the resulting selection, which the next
//! [`RenderFrame`](crate::RenderFrame) shows.

use std::time::{Duration, Instant};

use libghostty_vt::{
    selection::gesture::{
        Autoscroll, AutoscrollTickEvent, Behavior, Behaviors, DragEvent, Geometry, Gesture,
        PressEvent, ReleaseEvent,
    },
    terminal::{Point, PointCoordinate},
};

use crate::{
    engine::TerminalEngine,
    error::{EngineError, UpstreamResultExt as _},
    geometry::{SurfacePoint, ViewportPosition},
    selection::SelectionShape,
};

/// A left-button press that starts or continues a click sequence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectionPress {
    pub position: SurfacePoint,
    pub time: Instant,
    /// The longest pause between presses that still counts them as one double or triple click.
    pub repeat_interval: Duration,
    /// A triple click selects the command output under the pointer instead of its line.
    pub triple_click_selects_output: bool,
}

/// The pointer moving with the left button held after a [`SelectionPress`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectionDrag {
    pub position: SurfacePoint,
    pub shape: SelectionShape,
}

/// Which way a drag past the surface's top or bottom edge asks the viewport to scroll.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SelectionAutoscroll {
    #[default]
    None,
    Up,
    Down,
}

/// The upstream gesture and its reusable events.
pub(crate) struct SelectionGesture {
    gesture: Gesture<'static>,
    press: PressEvent<'static>,
    drag: DragEvent<'static>,
    release: ReleaseEvent<'static>,
    autoscroll: AutoscrollTickEvent<'static>,
    /// Press times are measured from here, since the gesture takes durations.
    epoch: Instant,
}

impl SelectionGesture {
    pub(crate) fn new() -> Result<Self, EngineError> {
        Ok(Self {
            gesture: Gesture::new().during("create the selection gesture")?,
            press: PressEvent::new().during("create a selection press")?,
            drag: DragEvent::new().during("create a selection drag")?,
            release: ReleaseEvent::new().during("create a selection release")?,
            autoscroll: AutoscrollTickEvent::new().during("create a selection autoscroll")?,
            epoch: Instant::now(),
        })
    }
}

impl TerminalEngine {
    /// Records a left-button press and installs what it selects: nothing for a single click,
    /// which also clears any selection, the word for a double click, and the line or command
    /// output for a triple click. Returns the click count, from 1 to 3.
    pub fn press_selection(&mut self, press: &SelectionPress) -> Result<u8, EngineError> {
        let at = self.viewport_position(press.position);
        let cell_width = f64::from(self.layout().cell.width());
        let gesture = &mut self.selection_gesture;
        let since_epoch = press.time.saturating_duration_since(gesture.epoch);
        let triple = if press.triple_click_selects_output {
            Behavior::Output
        } else {
            Behavior::Line
        };
        let behaviors = Behaviors::new()
            .with_single_click_behavior(Behavior::Cell)
            .with_double_click_behavior(Behavior::Word)
            .with_triple_click_behavior(triple);
        gesture
            .press
            .set_position(f64::from(press.position.x), f64::from(press.position.y))
            .and_then(|event| event.set_repeat_distance(cell_width))
            .and_then(|event| event.set_time(since_epoch))
            .and_then(|event| event.set_repeat_interval(press.repeat_interval))
            .and_then(|event| event.set_behaviors(&behaviors))
            .during("prepare a selection press")?;
        let grid_ref = self
            .terminal
            .grid_ref(viewport_point(at))
            .during("locate the pressed cell")?;
        let selection = gesture
            .press
            .apply(&mut gesture.gesture, &self.terminal, grid_ref)
            .during("apply a selection press")?;
        let clicks = gesture
            .gesture
            .click_count(&self.terminal)
            .during("read the click count")?;
        match selection {
            Some(selection) => {
                self.terminal
                    .set_selection(Some(&selection))
                    .during("install the pressed selection")?;
            }
            None if clicks == 1 => {
                self.terminal
                    .set_selection(None)
                    .during("clear the selection")?;
            }
            None => {}
        }
        Ok(clicks)
    }

    /// Extends the selection of the press in progress to `drag` and installs it, clearing the
    /// selection while the drag has not crossed into another cell's selecting half.
    ///
    /// Returns `None` without touching the selection when no press is in progress or the
    /// screen it started on is no longer shown.
    pub fn drag_selection(
        &mut self,
        drag: &SelectionDrag,
    ) -> Result<Option<SelectionAutoscroll>, EngineError> {
        if !self.selection_gesture_anchored()? {
            return Ok(None);
        }
        let at = self.viewport_position(drag.position);
        let geometry = self.selection_geometry();
        let gesture = &mut self.selection_gesture;
        gesture
            .drag
            .set_position(f64::from(drag.position.x), f64::from(drag.position.y))
            .and_then(|event| event.set_rectangle(drag.shape == SelectionShape::Rectangle))
            .during("prepare a selection drag")?;
        let grid_ref = self
            .terminal
            .grid_ref(viewport_point(at))
            .during("locate the dragged cell")?;
        let selection = gesture
            .drag
            .apply(&mut gesture.gesture, &self.terminal, grid_ref, geometry)
            .during("apply a selection drag")?;
        self.terminal
            .set_selection(selection.as_ref())
            .during("install the dragged selection")?;
        self.selection_autoscroll().map(Some)
    }

    /// Scrolls the viewport one row in the drag's autoscroll direction and extends the selection
    /// to the cell now under `drag`.
    ///
    /// Returns `None`, leaving the selection alone, once the gesture can no longer autoscroll,
    /// such as after the screen it started on was replaced.
    pub fn autoscroll_selection(
        &mut self,
        drag: &SelectionDrag,
    ) -> Result<Option<SelectionAutoscroll>, EngineError> {
        if self.selection_autoscroll()? == SelectionAutoscroll::None {
            return Ok(None);
        }
        let at = self.viewport_position(drag.position);
        let geometry = self.selection_geometry();
        let gesture = &mut self.selection_gesture;
        gesture
            .autoscroll
            .set_position(f64::from(drag.position.x), f64::from(drag.position.y))
            .and_then(|event| event.set_rectangle(drag.shape == SelectionShape::Rectangle))
            .during("prepare a selection autoscroll")?;
        let selection = gesture
            .autoscroll
            .apply(
                &mut gesture.gesture,
                &self.terminal,
                PointCoordinate {
                    x: at.column,
                    y: u32::from(at.row),
                },
                geometry,
            )
            .during("apply a selection autoscroll")?;
        if self.selection_click_count()? == 0 {
            return Ok(None);
        }
        self.terminal
            .set_selection(selection.as_ref())
            .during("install the autoscrolled selection")?;
        self.selection_autoscroll().map(Some)
    }

    /// Ends the drag of the press in progress at `position`, or off the grid without one, and
    /// keeps the click count so a nearby press can continue the click sequence.
    pub fn release_selection(&mut self, position: Option<SurfacePoint>) -> Result<(), EngineError> {
        let grid_ref = match position {
            Some(position) => Some(
                self.terminal
                    .grid_ref(viewport_point(self.viewport_position(position)))
                    .during("locate the released cell")?,
            ),
            None => None,
        };
        let gesture = &mut self.selection_gesture;
        gesture
            .release
            .apply(&mut gesture.gesture, &self.terminal, grid_ref)
            .during("apply a selection release")
    }

    /// Abandons the click sequence, such as when the program starts tracking the mouse.
    pub fn cancel_selection_gesture(&mut self) {
        self.selection_gesture.gesture.reset(&self.terminal);
    }

    /// Clicks in the current sequence, from 0 without one to 3.
    pub fn selection_click_count(&self) -> Result<u8, EngineError> {
        self.selection_gesture
            .gesture
            .click_count(&self.terminal)
            .during("read the click count")
    }

    fn selection_autoscroll(&self) -> Result<SelectionAutoscroll, EngineError> {
        let autoscroll = self
            .selection_gesture
            .gesture
            .autoscroll(&self.terminal)
            .during("read the selection autoscroll")?;
        Ok(match autoscroll {
            Autoscroll::Up => SelectionAutoscroll::Up,
            Autoscroll::Down => SelectionAutoscroll::Down,
            _ => SelectionAutoscroll::None,
        })
    }

    /// Whether a press is in progress on the screen it started on.
    fn selection_gesture_anchored(&self) -> Result<bool, EngineError> {
        if self.selection_click_count()? == 0 {
            return Ok(false);
        }
        Ok(self
            .selection_gesture
            .gesture
            .anchor(&self.terminal)
            .during("read the selection anchor")?
            .is_some())
    }

    fn selection_geometry(&self) -> Geometry {
        let layout = self.layout();
        Geometry {
            columns: u32::from(layout.grid.columns()),
            cell_width: layout.cell.width(),
            padding_left: layout.padding.left,
            screen_height: layout.surface_height_px(),
        }
    }
}

fn viewport_point(position: ViewportPosition) -> Point {
    Point::Viewport(PointCoordinate {
        x: position.column,
        y: u32::from(position.row),
    })
}
