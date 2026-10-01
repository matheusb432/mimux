#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CardinalDirection {
    Up,
    Right,
    Down,
    Left,
}

impl CardinalDirection {
    /// Maps an arrow key's `KeyboardEvent.key` value to its direction.
    pub(crate) fn from_arrow_key(key: &str) -> Option<Self> {
        match key {
            "ArrowUp" => Some(Self::Up),
            "ArrowRight" => Some(Self::Right),
            "ArrowDown" => Some(Self::Down),
            "ArrowLeft" => Some(Self::Left),
            _ => None,
        }
    }

    /// Returns the `(dx, dy)` screen offset of a `step` in this direction, with y growing
    /// downward.
    pub(crate) const fn offset(self, step: f64) -> (f64, f64) {
        match self {
            Self::Up => (0.0, -step),
            Self::Right => (step, 0.0),
            Self::Down => (0.0, step),
            Self::Left => (-step, 0.0),
        }
    }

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

#[cfg(test)]
mod tests {
    use super::CardinalDirection;

    #[test]
    fn arrow_keys_select_screen_offsets() {
        for (key, offset) in [
            ("ArrowUp", (0.0, -4.0)),
            ("ArrowRight", (4.0, 0.0)),
            ("ArrowDown", (0.0, 4.0)),
            ("ArrowLeft", (-4.0, 0.0)),
        ] {
            let direction = CardinalDirection::from_arrow_key(key).unwrap();
            assert_eq!(direction.offset(4.0), offset);
        }
        assert_eq!(CardinalDirection::from_arrow_key("Enter"), None);
    }
}
