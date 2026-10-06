use std::fmt::{self, Display, Formatter};

use thiserror::Error;

pub mod preset_color;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct RgbColor([u8; 3]);

impl RgbColor {
    #[must_use]
    pub const fn from_rgb(red: u8, green: u8, blue: u8) -> Self {
        Self([red, green, blue])
    }

    /// Returns the red, green, and blue channels, in that order.
    #[must_use]
    pub const fn components(self) -> [u8; 3] {
        self.0
    }

    pub fn try_new(value: &str) -> Result<Self, RgbColorError> {
        let normalized = value.trim();
        let [
            b'#',
            red_high,
            red_low,
            green_high,
            green_low,
            blue_high,
            blue_low,
        ] = normalized.as_bytes()
        else {
            return Err(RgbColorError {
                value: value.to_owned(),
            });
        };
        let Some(red) = rgb_component(*red_high, *red_low) else {
            return Err(RgbColorError {
                value: value.to_owned(),
            });
        };
        let Some(green) = rgb_component(*green_high, *green_low) else {
            return Err(RgbColorError {
                value: value.to_owned(),
            });
        };
        let Some(blue) = rgb_component(*blue_high, *blue_low) else {
            return Err(RgbColorError {
                value: value.to_owned(),
            });
        };

        Ok(Self::from_rgb(red, green, blue))
    }
}

impl Display for RgbColor {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "#{:02x}{:02x}{:02x}",
            self.0[0], self.0[1], self.0[2]
        )
    }
}

#[derive(Debug, Error)]
#[error("color must use #rrggbb RGB notation: {value}")]
pub struct RgbColorError {
    value: String,
}

fn rgb_component(high: u8, low: u8) -> Option<u8> {
    Some(hex_digit(high)? * 16 + hex_digit(low)?)
}

fn hex_digit(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}
