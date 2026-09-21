#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CardinalDirection {
    Up,
    Right,
    Down,
    Left,
}

impl CardinalDirection {
    pub(super) const fn data_value(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Right => "right",
            Self::Down => "down",
            Self::Left => "left",
        }
    }

    pub(super) const fn icon(self) -> icondata::Icon {
        match self {
            Self::Up => icondata::LuChevronUp,
            Self::Right => icondata::LuChevronRight,
            Self::Down => icondata::LuChevronDown,
            Self::Left => icondata::LuChevronLeft,
        }
    }
}

/// Accessible labels shared by cardinal-direction controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectionalInputLabels {
    pub(super) group: String,
    up: String,
    right: String,
    down: String,
    left: String,
}

impl DirectionalInputLabels {
    pub fn new(
        group: impl Into<String>,
        up: impl Into<String>,
        right: impl Into<String>,
        down: impl Into<String>,
        left: impl Into<String>,
    ) -> Self {
        Self {
            group: group.into(),
            up: up.into(),
            right: right.into(),
            down: down.into(),
            left: left.into(),
        }
    }

    pub(super) fn direction(&self, direction: CardinalDirection) -> String {
        match direction {
            CardinalDirection::Up => self.up.clone(),
            CardinalDirection::Right => self.right.clone(),
            CardinalDirection::Down => self.down.clone(),
            CardinalDirection::Left => self.left.clone(),
        }
    }
}
