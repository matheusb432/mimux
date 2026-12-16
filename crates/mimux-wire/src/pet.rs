//! Settings exchanged between the desktop pet and the native settings picker.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PetLook {
    #[default]
    VioletRadioBot,
    MintSprout,
    CoralOwl,
}

impl PetLook {
    pub const ALL: [Self; 3] = [Self::VioletRadioBot, Self::MintSprout, Self::CoralOwl];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::VioletRadioBot => "Violet radio bot",
            Self::MintSprout => "Mint sprout",
            Self::CoralOwl => "Coral owl",
        }
    }
}

/// One of Mimo's art pixels in screen pixels at the 100% size of the default frame.
const ART_PIXEL_PX_AT_ONE: u16 = 6;
/// Saved sizes within this of a size's factor read as that size.
const SAVED_FACTOR_TOLERANCE: f32 = 0.01;

/// The size the user picks for Mimo, named by its share of the 100% size. Every size keeps his
/// art pixels whole: 75% would leave them 4.5 screen pixels wide, so the size below 100% is
/// two-thirds.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(try_from = "f32", into = "f32")]
pub enum Scale {
    Half,
    TwoThirds,
    #[default]
    One,
    OneAndHalf,
    Two,
    Three,
}

impl Scale {
    pub const ALL: [Self; 6] = [
        Self::Half,
        Self::TwoThirds,
        Self::One,
        Self::OneAndHalf,
        Self::Two,
        Self::Three,
    ];

    #[must_use]
    pub fn art_pixel_px(self) -> u16 {
        match self {
            Self::Half => 3,
            Self::TwoThirds => 4,
            Self::One => ART_PIXEL_PX_AT_ONE,
            Self::OneAndHalf => 9,
            Self::Two => 12,
            Self::Three => 18,
        }
    }

    #[must_use]
    pub fn factor(self) -> f32 {
        f32::from(self.art_pixel_px()) / f32::from(ART_PIXEL_PX_AT_ONE)
    }

    /// The factor the menus, the usage line, and the panels take: below 100%, their text would
    /// be too small to read, so they keep their 100% size.
    #[must_use]
    pub fn chrome_factor(self) -> f32 {
        self.factor().max(1.0)
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Half => "50%",
            Self::TwoThirds => "67%",
            Self::One => "100%",
            Self::OneAndHalf => "150%",
            Self::Two => "200%",
            Self::Three => "300%",
        }
    }
}

impl TryFrom<f32> for Scale {
    type Error = &'static str;

    fn try_from(value: f32) -> Result<Self, Self::Error> {
        // Retired 400% settings migrate to the largest supported size.
        let value = if (value - 4.0).abs() < SAVED_FACTOR_TOLERANCE {
            3.0
        } else {
            value
        };
        Self::ALL
            .into_iter()
            .find(|scale| (scale.factor() - value).abs() < SAVED_FACTOR_TOLERANCE)
            .ok_or("scale must be 0.5, 0.67, 1, 1.5, 2, or 3")
    }
}

impl From<Scale> for f32 {
    fn from(scale: Scale) -> Self {
        scale.factor()
    }
}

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

    #[must_use]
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

    #[must_use]
    pub fn label(self) -> String {
        format!("{}%", self.percent)
    }

    /// The size the widget drew at while it followed Mimo's `scale`, for a widget saved before it
    /// had a size of its own.
    #[must_use]
    pub fn from_pet_scale(scale: Scale) -> Self {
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetStyle {
    /// Older files name the compact looks this replaces.
    #[serde(alias = "line", alias = "badge")]
    Block,
    /// Older files name the ribbon, which also showed a meter and the reset.
    #[default]
    #[serde(alias = "ribbon")]
    Card,
}

impl WidgetStyle {
    pub const ALL: [Self; 2] = [Self::Block, Self::Card];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Block => "Block",
            Self::Card => "Card",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Attachment {
    #[default]
    Free,
    PetFeet,
}

/// Where Mimo's feet rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FloorChoice {
    ScreenBottom,
    /// A height the user picked on the screen.
    Picked,
}

/// Where Mimo walks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WalkingChoice {
    /// His window's own width, where he starts.
    DefaultWidth,
    WholeScreen,
    /// A range the user picked on the screen.
    Picked,
}

/// A change the GUI settings picker asks of the running pet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "request",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum DeskRequest {
    SetPetVisible { is_visible: bool },
    SetUsageVisible { is_visible: bool },
    SetScale { scale: Scale },
    SetLook { look: PetLook },
    SetUsageStyle { style: WidgetStyle },
    SetUsageAttachment { attachment: Attachment },
    SetUsageFiveHourShown { is_shown: bool },
    SetUsageScale { scale: WidgetScale },
    ResetUsagePosition,
    ResetPetPosition,
    FloorBottom,
    ChooseFloor,
    WalkDefaultWidth,
    WalkScreen,
    ChooseWalkRange,
}

/// The running pet’s settings, as the GUI picker shows them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskSettings {
    pub is_pet_visible: bool,
    pub is_usage_visible: bool,
    pub scale: Scale,
    #[serde(default)]
    pub look: PetLook,
    pub usage_style: WidgetStyle,
    pub usage_attachment: Attachment,
    /// A pet started before the widget could show the 5-hour window publishes no such field.
    #[serde(default)]
    pub is_usage_five_hour_shown: bool,
    /// A pet started before the widget had a size of its own publishes no such field.
    #[serde(default)]
    pub usage_scale: WidgetScale,
    pub floor: FloorChoice,
    pub walking: WalkingChoice,
}

impl DeskSettings {
    /// The settings once the pet carries out `request`, as far as the request alone tells; a
    /// picker's outcome waits for the pet to publish it.
    #[must_use]
    pub fn after(mut self, request: DeskRequest) -> Self {
        match request {
            DeskRequest::SetPetVisible { is_visible } => self.is_pet_visible = is_visible,
            DeskRequest::SetUsageVisible { is_visible } => self.is_usage_visible = is_visible,
            DeskRequest::SetScale { scale } => self.scale = scale,
            DeskRequest::SetLook { look } => self.look = look,
            DeskRequest::SetUsageStyle { style } => self.usage_style = style,
            DeskRequest::SetUsageAttachment { attachment } => self.usage_attachment = attachment,
            DeskRequest::SetUsageFiveHourShown { is_shown } => {
                self.is_usage_five_hour_shown = is_shown;
            }
            DeskRequest::SetUsageScale { scale } => self.usage_scale = scale,
            DeskRequest::ResetUsagePosition => self.usage_attachment = Attachment::Free,
            DeskRequest::ResetPetPosition => {
                self.is_pet_visible = true;
                self.floor = FloorChoice::ScreenBottom;
                self.walking = WalkingChoice::DefaultWidth;
            }
            DeskRequest::FloorBottom => self.floor = FloorChoice::ScreenBottom,
            DeskRequest::WalkDefaultWidth => self.walking = WalkingChoice::DefaultWidth,
            DeskRequest::WalkScreen => self.walking = WalkingChoice::WholeScreen,
            DeskRequest::ChooseFloor | DeskRequest::ChooseWalkRange => {
                self.is_pet_visible = true;
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn saved_scales_accept_supported_sizes_and_migrate_the_retired_size() {
        for scale in Scale::ALL {
            let json = serde_json::to_string(&scale).unwrap();
            assert_eq!(serde_json::from_str::<Scale>(&json).unwrap(), scale);
        }
        assert_eq!(serde_json::from_str::<Scale>("4").unwrap(), Scale::Three);
        assert_eq!(
            serde_json::from_str::<Scale>("0.67").unwrap(),
            Scale::TwoThirds
        );
        for json in ["0", "0.75", "5", "-1", "1.25", "null", "\"2\""] {
            assert!(serde_json::from_str::<Scale>(json).is_err(), "{json}");
        }
    }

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
