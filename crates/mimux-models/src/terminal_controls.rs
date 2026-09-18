mod geometry;

use std::collections::HashSet;

use nutype::nutype;

use crate::{SetField, TERMINAL_ACTIONS_MAX, TerminalActionId, TerminalBuiltInAction};

pub const TERMINAL_CONTROLS_MAX: usize = 12;
pub const TERMINAL_CONTROL_GAP: f64 = 8.0;
pub const TERMINAL_CONTROL_GRID: f64 = 4.0;
const DIMENSION_MAX: f64 = 16_384.0;

#[nutype(
    validate(greater = 0),
    derive(
        Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display
    )
)]
pub struct TerminalControlsId(i64);

#[nutype(
    validate(greater = 0),
    derive(Debug, Clone, Copy, PartialEq, Eq, AsRef)
)]
pub struct TerminalControlsRevision(i64);

#[nutype(
    validate(greater = 0),
    derive(Debug, Clone, Copy, PartialEq, Eq, AsRef)
)]
pub struct TerminalControlAppearanceRevision(i64);

#[nutype(sanitize(trim), validate(predicate = |value| !value.is_empty() && value.len() <= 64 && !value.chars().any(char::is_control)), derive(Debug, Clone, PartialEq, Eq, AsRef, Display))]
pub struct TerminalControlsTitle(String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TerminalControlWidget {
    KeyboardJoystick,
    KeyboardDpad,
    ArrowKeys,
    ScrollRoller,
    CommandMenu,
    QuickRead,
}

impl TerminalControlWidget {
    pub const ALL: [Self; 6] = [
        Self::KeyboardJoystick,
        Self::KeyboardDpad,
        Self::ArrowKeys,
        Self::ScrollRoller,
        Self::CommandMenu,
        Self::QuickRead,
    ];
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::KeyboardJoystick => "keyboard_joystick",
            Self::KeyboardDpad => "keyboard_dpad",
            Self::ArrowKeys => "arrow_keys",
            Self::ScrollRoller => "scroll_roller",
            Self::CommandMenu => "command_menu",
            Self::QuickRead => "quick_read",
        }
    }
}

pub const TERMINAL_CONTROL_APPEARANCES_MAX: usize =
    TERMINAL_ACTIONS_MAX + TerminalBuiltInAction::ALL.len() + TerminalControlWidget::ALL.len();
impl TryFrom<&str> for TerminalControlWidget {
    type Error = TerminalControlsError;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|widget| widget.id() == value)
            .ok_or(TerminalControlsError::Widget)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TerminalControlOpacityBehavior {
    Opaque,
    #[default]
    TranslucentUntilInteraction,
    Translucent,
}

impl TerminalControlOpacityBehavior {
    pub const ALL: [Self; 3] = [
        Self::Opaque,
        Self::TranslucentUntilInteraction,
        Self::Translucent,
    ];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Opaque => "opaque",
            Self::TranslucentUntilInteraction => "translucent_until_interaction",
            Self::Translucent => "translucent",
        }
    }
}

impl TryFrom<&str> for TerminalControlOpacityBehavior {
    type Error = TerminalControlsError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|behavior| behavior.id() == value)
            .ok_or(TerminalControlsError::OpacityBehavior)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TerminalControlTarget {
    Widget(TerminalControlWidget),
    Action(TerminalActionId),
}

impl TerminalControlTarget {
    #[must_use]
    pub const fn default_opacity_behavior(self) -> TerminalControlOpacityBehavior {
        match self {
            Self::Widget(
                TerminalControlWidget::KeyboardJoystick
                | TerminalControlWidget::KeyboardDpad
                | TerminalControlWidget::ArrowKeys,
            ) => TerminalControlOpacityBehavior::Translucent,
            Self::Widget(TerminalControlWidget::CommandMenu) => {
                TerminalControlOpacityBehavior::Opaque
            }
            Self::Widget(
                TerminalControlWidget::ScrollRoller | TerminalControlWidget::QuickRead,
            )
            | Self::Action(_) => TerminalControlOpacityBehavior::TranslucentUntilInteraction,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalControlAppearance {
    target: TerminalControlTarget,
    opacity_behavior: TerminalControlOpacityBehavior,
    revision: TerminalControlAppearanceRevision,
}

impl TerminalControlAppearance {
    #[must_use]
    pub const fn new(
        target: TerminalControlTarget,
        opacity_behavior: TerminalControlOpacityBehavior,
        revision: TerminalControlAppearanceRevision,
    ) -> Self {
        Self {
            target,
            opacity_behavior,
            revision,
        }
    }

    #[must_use]
    pub const fn target(self) -> TerminalControlTarget {
        self.target
    }

    #[must_use]
    pub const fn opacity_behavior(self) -> TerminalControlOpacityBehavior {
        self.opacity_behavior
    }

    #[must_use]
    pub const fn revision(self) -> TerminalControlAppearanceRevision {
        self.revision
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalControlFootprint {
    width: f64,
    height: f64,
}
impl TerminalControlFootprint {
    const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
    const fn square(size: f64) -> Self {
        Self::new(size, size)
    }
    #[must_use]
    pub const fn width(self) -> f64 {
        self.width
    }
    #[must_use]
    pub const fn height(self) -> f64 {
        self.height
    }
}

impl TerminalControlTarget {
    #[must_use]
    pub const fn footprint(self) -> TerminalControlFootprint {
        match self {
            Self::Widget(TerminalControlWidget::KeyboardDpad) => {
                TerminalControlFootprint::square(96.0)
            }
            Self::Widget(TerminalControlWidget::ArrowKeys) => {
                TerminalControlFootprint::new(160.0, 40.0)
            }
            Self::Widget(
                TerminalControlWidget::KeyboardJoystick | TerminalControlWidget::ScrollRoller,
            ) => TerminalControlFootprint::square(64.0),
            _ => TerminalControlFootprint::square(48.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalControlFrame {
    width: f64,
    height: f64,
}
impl TerminalControlFrame {
    pub fn try_new(width: f64, height: f64) -> Result<Self, TerminalControlsError> {
        if ![width, height]
            .into_iter()
            .all(|value| value.is_finite() && (1.0..=DIMENSION_MAX).contains(&value))
        {
            return Err(TerminalControlsError::Dimensions);
        }
        Ok(Self { width, height })
    }
    #[must_use]
    pub const fn width(self) -> f64 {
        self.width
    }
    #[must_use]
    pub const fn height(self) -> f64 {
        self.height
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TerminalControlPoint {
    x: f64,
    y: f64,
}
impl TerminalControlPoint {
    pub fn try_new(x: f64, y: f64) -> Result<Self, TerminalControlsError> {
        if ![x, y]
            .into_iter()
            .all(|value| value.is_finite() && (0.0..=DIMENSION_MAX).contains(&value))
        {
            return Err(TerminalControlsError::Position);
        }
        Ok(Self { x, y })
    }
    #[must_use]
    pub const fn x(self) -> f64 {
        self.x
    }
    #[must_use]
    pub const fn y(self) -> f64 {
        self.y
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalControlPlacement {
    target: TerminalControlTarget,
    point: TerminalControlPoint,
}
impl TerminalControlPlacement {
    #[must_use]
    pub const fn new(target: TerminalControlTarget, point: TerminalControlPoint) -> Self {
        Self { target, point }
    }
    #[must_use]
    pub const fn target(self) -> TerminalControlTarget {
        self.target
    }
    #[must_use]
    pub const fn point(self) -> TerminalControlPoint {
        self.point
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalControlVariant {
    viewport: TerminalControlFrame,
    screen: TerminalControlFrame,
    placements: Vec<TerminalControlPlacement>,
}
impl TerminalControlVariant {
    pub fn try_new(
        viewport: TerminalControlFrame,
        screen: TerminalControlFrame,
        placements: Vec<TerminalControlPlacement>,
    ) -> Result<Self, TerminalControlsError> {
        if placements.len() > TERMINAL_CONTROLS_MAX {
            return Err(TerminalControlsError::Limit);
        }
        let mut targets = HashSet::new();
        if placements
            .iter()
            .any(|placement| !targets.insert(placement.target))
        {
            return Err(TerminalControlsError::Duplicate);
        }
        Ok(Self {
            viewport,
            screen,
            placements,
        })
    }
    #[must_use]
    pub const fn viewport(&self) -> TerminalControlFrame {
        self.viewport
    }
    #[must_use]
    pub const fn screen(&self) -> TerminalControlFrame {
        self.screen
    }
    #[must_use]
    pub fn placements(&self) -> &[TerminalControlPlacement] {
        &self.placements
    }
    #[must_use]
    pub fn contains(&self, target: TerminalControlTarget) -> bool {
        self.placements
            .iter()
            .any(|placement| placement.target == target)
    }
    pub fn remove(&mut self, target: TerminalControlTarget) {
        self.placements
            .retain(|placement| placement.target != target);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalControlVariants {
    hidden: TerminalControlVariant,
    shown: TerminalControlVariant,
}
impl TerminalControlVariants {
    #[must_use]
    pub const fn new(hidden: TerminalControlVariant, shown: TerminalControlVariant) -> Self {
        Self { hidden, shown }
    }
    #[must_use]
    pub const fn variant(&self, keyboard_shown: bool) -> &TerminalControlVariant {
        if keyboard_shown {
            &self.shown
        } else {
            &self.hidden
        }
    }
    pub const fn variant_mut(&mut self, keyboard_shown: bool) -> &mut TerminalControlVariant {
        if keyboard_shown {
            &mut self.shown
        } else {
            &mut self.hidden
        }
    }
}
impl Default for TerminalControlVariants {
    fn default() -> Self {
        let make = |height| {
            let frame = TerminalControlFrame {
                width: 390.0,
                height,
            };
            let mut variant = TerminalControlVariant {
                viewport: frame,
                screen: TerminalControlFrame {
                    width: 390.0,
                    height: 844.0,
                },
                placements: [
                    TerminalControlWidget::KeyboardJoystick,
                    TerminalControlWidget::ScrollRoller,
                    TerminalControlWidget::CommandMenu,
                    TerminalControlWidget::QuickRead,
                ]
                .into_iter()
                .map(|widget| {
                    TerminalControlPlacement::new(
                        TerminalControlTarget::Widget(widget),
                        TerminalControlPoint::default(),
                    )
                })
                .collect(),
            };
            variant.restore(frame, variant.screen);
            variant
        };
        Self::new(make(520.0), make(256.0))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalControls {
    id: TerminalControlsId,
    title: TerminalControlsTitle,
    revision: TerminalControlsRevision,
    variants: TerminalControlVariants,
}
impl TerminalControls {
    #[must_use]
    pub const fn new(
        id: TerminalControlsId,
        title: TerminalControlsTitle,
        revision: TerminalControlsRevision,
        variants: TerminalControlVariants,
    ) -> Self {
        Self {
            id,
            title,
            revision,
            variants,
        }
    }
    #[must_use]
    pub const fn id(&self) -> TerminalControlsId {
        self.id
    }
    #[must_use]
    pub const fn title(&self) -> &TerminalControlsTitle {
        &self.title
    }
    #[must_use]
    pub const fn revision(&self) -> TerminalControlsRevision {
        self.revision
    }
    #[must_use]
    pub const fn variants(&self) -> &TerminalControlVariants {
        &self.variants
    }
}

#[derive(Clone, Debug, Default)]
pub struct TerminalControlsChanges {
    pub title: SetField<TerminalControlsTitle>,
    pub variants: SetField<TerminalControlVariants>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalControlProjection {
    visible: Vec<TerminalControlPlacement>,
    overflow: Vec<TerminalControlTarget>,
    overflow_point: TerminalControlPoint,
}
impl TerminalControlProjection {
    #[must_use]
    pub fn visible(&self) -> &[TerminalControlPlacement] {
        &self.visible
    }
    #[must_use]
    pub fn overflow(&self) -> &[TerminalControlTarget] {
        &self.overflow
    }
    #[must_use]
    pub const fn overflow_point(&self) -> TerminalControlPoint {
        self.overflow_point
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TerminalControlsError {
    #[error("unknown terminal control widget")]
    Widget,
    #[error("unknown terminal control opacity behavior")]
    OpacityBehavior,
    #[error("control dimensions must be finite and between 1 and 16384 pixels")]
    Dimensions,
    #[error("control coordinates must be finite and between 0 and 16384 pixels")]
    Position,
    #[error("a keyboard variant allows at most 12 controls")]
    Limit,
    #[error("a keyboard variant cannot contain duplicate controls")]
    Duplicate,
}

#[cfg(test)]
mod tests;
