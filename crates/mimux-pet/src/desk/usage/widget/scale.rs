//! The usage widget's own size, apart from Clawd's: a share of its 100% size in steps fine enough
//! to fit it to any display. Its text and lines need no whole art pixels, so it takes any step.

use serde::{Deserialize, Serialize};

use crate::desk::scale::Scale;

const PERCENT_MIN: u16 = 50;
const PERCENT_MAX: u16 = 300;
const PERCENT_STEP: u16 = 10;

/// The usage widget's size in percent of its 100% size: from 50 to 300, a multiple of 10.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub struct WidgetScale {
    percent: u16,
}

impl WidgetScale {
    pub const ONE: Self = Self { percent: 100 };

    pub fn factor(self) -> f32 {
        f32::from(self.percent) / 100.0
    }

    /// The next size down, `None` at the smallest.
    #[must_use]
    pub fn smaller(self) -> Option<Self> {
        Self::try_from(self.percent - PERCENT_STEP).ok()
    }

    /// The next size up, `None` at the largest.
    #[must_use]
    pub fn larger(self) -> Option<Self> {
        Self::try_from(self.percent + PERCENT_STEP).ok()
    }

    pub fn label(self) -> String {
        format!("{}%", self.percent)
    }

    /// The size the widget drew at while it followed Clawd's `scale`, for a widget saved before it
    /// had a size of its own.
    pub(in crate::desk) fn from_pet_scale(scale: Scale) -> Self {
        let percent = match scale {
            Scale::Half | Scale::TwoThirds | Scale::One => 100,
            Scale::OneAndHalf => 150,
            Scale::Two => 200,
            Scale::Three => 300,
        };
        Self { percent }
    }
}

impl Default for WidgetScale {
    fn default() -> Self {
        Self::ONE
    }
}

impl TryFrom<u16> for WidgetScale {
    type Error = &'static str;

    fn try_from(percent: u16) -> Result<Self, Self::Error> {
        if (PERCENT_MIN..=PERCENT_MAX).contains(&percent) && percent.is_multiple_of(PERCENT_STEP) {
            Ok(Self { percent })
        } else {
            Err("the usage widget's size must be 50 to 300 percent in steps of 10")
        }
    }
}

impl From<WidgetScale> for u16 {
    fn from(scale: WidgetScale) -> Self {
        scale.percent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_step_by_ten_percent_between_half_and_triple() {
        let smallest = WidgetScale::try_from(50).unwrap();
        let largest = WidgetScale::try_from(300).unwrap();

        assert_eq!(smallest.smaller(), None);
        assert_eq!(largest.larger(), None);
        assert_eq!(
            WidgetScale::ONE
                .smaller()
                .map(WidgetScale::label)
                .as_deref(),
            Some("90%")
        );
        assert_eq!(
            WidgetScale::ONE.larger().map(WidgetScale::label).as_deref(),
            Some("110%")
        );
        for percent in [0, 40, 95, 310, 1000] {
            assert!(WidgetScale::try_from(percent).is_err(), "{percent}");
        }
        assert_eq!(
            serde_json::from_str::<WidgetScale>("80").unwrap().label(),
            "80%"
        );
        assert!(serde_json::from_str::<WidgetScale>("85").is_err());
    }

    #[test]
    fn a_widget_saved_before_its_own_size_keeps_the_size_it_drew_at() {
        let percents = Scale::ALL.map(|scale| WidgetScale::from_pet_scale(scale).percent);
        assert_eq!(percents, [100, 100, 100, 150, 200, 300]);
    }
}
