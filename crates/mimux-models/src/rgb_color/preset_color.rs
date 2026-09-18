use thiserror::Error;

use super::RgbColor;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PresetColor {
    MimuxOrange,
    Pink,
    Red,
    Amber,
    Lime,
    Green,
    Teal,
    Cyan,
    Blue,
    Violet,
}

impl PresetColor {
    pub const ALL: [Self; 10] = [
        Self::MimuxOrange,
        Self::Pink,
        Self::Red,
        Self::Amber,
        Self::Lime,
        Self::Green,
        Self::Teal,
        Self::Cyan,
        Self::Blue,
        Self::Violet,
    ];

    #[must_use]
    pub const fn rgb(self) -> RgbColor {
        let [red, green, blue] = match self {
            Self::MimuxOrange => [0xf4, 0x77, 0x00],
            Self::Pink => [0xef, 0x72, 0xa8],
            Self::Red => [0xef, 0x62, 0x5c],
            Self::Amber => [0xe6, 0xa2, 0x3c],
            Self::Lime => [0x9a, 0xc5, 0x3f],
            Self::Green => [0x49, 0xae, 0x68],
            Self::Teal => [0x39, 0xa8, 0x9f],
            Self::Cyan => [0x47, 0xb7, 0xcf],
            Self::Blue => [0x62, 0x8e, 0xe8],
            Self::Violet => [0x9a, 0x7b, 0xe8],
        };
        RgbColor::from_rgb(red, green, blue)
    }
}

impl TryFrom<RgbColor> for PresetColor {
    type Error = PresetColorError;

    fn try_from(color: RgbColor) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.rgb() == color)
            .ok_or(PresetColorError)
    }
}

#[derive(Debug, Error)]
#[error("color must be a preset")]
pub struct PresetColorError;
