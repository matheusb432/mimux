use mimux_models::rgb_color::RgbColor;

#[derive(Clone, Copy)]
pub(super) enum ColorComponent {
    Hue,
    Saturation,
    Brightness,
}

impl ColorComponent {
    pub(super) const fn maximum(self) -> u16 {
        match self {
            Self::Hue => 360,
            Self::Saturation | Self::Brightness => 100,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct HsvColor {
    hue_degrees: f64,
    saturation_ratio: f64,
    brightness_ratio: f64,
}

impl HsvColor {
    pub(super) fn from_rgb(color: RgbColor) -> Self {
        let [red, green, blue] = color.components().map(|channel| f64::from(channel) / 255.0);
        let maximum = red.max(green).max(blue);
        let minimum = red.min(green).min(blue);
        let difference = maximum - minimum;
        let hue_degrees = if difference <= f64::EPSILON {
            0.0
        } else if red >= green && red >= blue {
            60.0 * ((green - blue) / difference).rem_euclid(6.0)
        } else if green >= blue {
            60.0 * ((blue - red) / difference + 2.0)
        } else {
            60.0 * ((red - green) / difference + 4.0)
        };
        Self {
            hue_degrees,
            saturation_ratio: if maximum <= f64::EPSILON {
                0.0
            } else {
                difference / maximum
            },
            brightness_ratio: maximum,
        }
    }

    pub(super) fn rgb(self) -> RgbColor {
        let chroma = self.brightness_ratio * self.saturation_ratio;
        let secondary = chroma * (1.0 - (self.hue_degrees / 60.0 % 2.0 - 1.0).abs());
        let offset = self.brightness_ratio - chroma;
        let channels = match self.hue_degrees {
            hue if hue < 60.0 => [chroma, secondary, 0.0],
            hue if hue < 120.0 => [secondary, chroma, 0.0],
            hue if hue < 180.0 => [0.0, chroma, secondary],
            hue if hue < 240.0 => [0.0, secondary, chroma],
            hue if hue < 300.0 => [secondary, 0.0, chroma],
            _ => [chroma, 0.0, secondary],
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "bounded HSV channels round to 0..=255"
        )]
        let [red, green, blue] = channels.map(|channel| ((channel + offset) * 255.0).round() as u8);
        RgbColor::from_rgb(red, green, blue)
    }

    pub(super) const fn component(self, component: ColorComponent) -> f64 {
        match component {
            ColorComponent::Hue => self.hue_degrees,
            ColorComponent::Saturation => self.saturation_ratio * 100.0,
            ColorComponent::Brightness => self.brightness_ratio * 100.0,
        }
    }

    pub(super) fn with_component(self, component: ColorComponent, raw: &str) -> Option<Self> {
        let value = raw.parse::<f64>().ok()?;
        if !value.is_finite() || !(0.0..=f64::from(component.maximum())).contains(&value) {
            return None;
        }
        Some(match component {
            ColorComponent::Hue => Self {
                hue_degrees: value,
                ..self
            },
            ColorComponent::Saturation => Self {
                saturation_ratio: value / 100.0,
                ..self
            },
            ColorComponent::Brightness => Self {
                brightness_ratio: value / 100.0,
                ..self
            },
        })
    }

    pub(super) fn with_position(self, x_ratio: f64, y_ratio: f64) -> Option<Self> {
        if !x_ratio.is_finite() || !y_ratio.is_finite() {
            return None;
        }
        Some(Self {
            saturation_ratio: x_ratio.clamp(0.0, 1.0),
            brightness_ratio: 1.0 - y_ratio.clamp(0.0, 1.0),
            ..self
        })
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::rgb_color::RgbColor;

    use super::{ColorComponent, HsvColor};

    #[test]
    fn rgb_round_trip_preserves_channels_including_grays_and_primary_colors() {
        let channels = [0, 1, 32, 127, 128, 254, 255];
        let width = channels.len();
        for index in 0..width.pow(3) {
            let color = RgbColor::from_rgb(
                channels[index / (width * width)],
                channels[index / width % width],
                channels[index % width],
            );
            assert_eq!(HsvColor::from_rgb(color).rgb(), color);
        }
    }

    #[test]
    fn hue_survives_black_and_unsaturated_selections() {
        let color = HsvColor::from_rgb(RgbColor::from_rgb(0, 0, 255));
        let black = color
            .with_component(ColorComponent::Brightness, "0")
            .unwrap();
        assert_eq!(black.rgb(), RgbColor::from_rgb(0, 0, 0));
        let gray = black.with_position(0.0, 0.0).unwrap();
        assert_eq!(gray.rgb(), RgbColor::from_rgb(255, 255, 255));
        assert_eq!(
            gray.with_position(1.0, 0.0).unwrap().rgb(),
            RgbColor::from_rgb(0, 0, 255)
        );
    }

    #[test]
    fn controls_bound_drag_positions_and_reject_invalid_slider_values() {
        let color = HsvColor::from_rgb(RgbColor::from_rgb(255, 0, 0));
        assert_eq!(
            color.with_position(2.0, -1.0).unwrap().rgb(),
            RgbColor::from_rgb(255, 0, 0)
        );
        assert!(color.with_position(f64::NAN, 0.0).is_none());
        for component in [
            ColorComponent::Hue,
            ColorComponent::Saturation,
            ColorComponent::Brightness,
        ] {
            for raw in ["NaN", "inf", "-1", "361", ""] {
                assert!(color.with_component(component, raw).is_none());
            }
        }
        assert_eq!(
            color
                .with_component(ColorComponent::Hue, "360")
                .unwrap()
                .rgb(),
            color.rgb()
        );
    }
}
