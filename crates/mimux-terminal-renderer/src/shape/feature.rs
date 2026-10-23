//! OpenType feature settings the shaper applies.
//!
//! The configuration decoder parses Ghostty's `font-feature` syntax into
//! [`mimux_models::ghostty::config::FontFeature`]; the shaper takes those values unchanged.

use mimux_models::ghostty::config;

/// One OpenType feature setting.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FontFeature {
    /// Feature tag.
    pub tag: [u8; 4],
    /// Feature value; 0 disables and 1 enables boolean features.
    pub value: u32,
}

impl FontFeature {
    /// Ghostty enables standard ligatures unless a setting turns them off.
    pub const DEFAULTS: [Self; 1] = [Self {
        tag: *b"liga",
        value: 1,
    }];
}

impl From<config::FontFeature> for FontFeature {
    fn from(feature: config::FontFeature) -> Self {
        Self {
            tag: feature.tag.bytes(),
            value: feature.value,
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::ghostty::config::FontFeatureTag;

    use super::*;

    #[test]
    fn configured_features_keep_their_tag_and_value() {
        let configured = config::FontFeature {
            tag: FontFeatureTag::try_new(*b"cv01").unwrap(),
            value: 3,
        };
        assert_eq!(
            FontFeature::from(configured),
            FontFeature {
                tag: *b"cv01",
                value: 3
            }
        );
    }
}
