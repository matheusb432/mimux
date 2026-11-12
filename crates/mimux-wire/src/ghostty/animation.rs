use mimux_models::ghostty::config::CustomShaderAnimation;
use serde::{Deserialize, Serialize};

/// `custom-shader-animation` in JSON: `false` and `true` as booleans, which desktops and pickers of
/// earlier versions read and write, and `"always"` by name.
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(untagged)]
pub(super) enum AnimationJson {
    Enabled(bool),
    Named(AnimationName),
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AnimationName {
    Always,
}

impl From<CustomShaderAnimation> for AnimationJson {
    fn from(animation: CustomShaderAnimation) -> Self {
        match animation {
            CustomShaderAnimation::Disabled => Self::Enabled(false),
            CustomShaderAnimation::Focused => Self::Enabled(true),
            CustomShaderAnimation::Always => Self::Named(AnimationName::Always),
        }
    }
}

impl From<AnimationJson> for CustomShaderAnimation {
    fn from(animation: AnimationJson) -> Self {
        match animation {
            AnimationJson::Enabled(false) => Self::Disabled,
            AnimationJson::Enabled(true) => Self::Focused,
            AnimationJson::Named(AnimationName::Always) => Self::Always,
        }
    }
}

/// The value Ghostty's `custom-shader-animation` takes for `animation`.
pub(super) const fn ghostty_value(animation: CustomShaderAnimation) -> &'static str {
    match animation {
        CustomShaderAnimation::Disabled => "false",
        CustomShaderAnimation::Focused => "true",
        CustomShaderAnimation::Always => "always",
    }
}
