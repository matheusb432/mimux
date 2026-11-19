//! Codecs for a git project's tag patterns.

use gtl_models::tags::{TagPatternName, TagPatternSet, TagTemplate};

use crate::v1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("protobuf message holds invalid project tag patterns")]
pub struct ProjectTagPatternsCodecError;

#[must_use]
pub fn encode_tag_patterns(patterns: &TagPatternSet) -> v1::ProjectTagPatterns {
    v1::ProjectTagPatterns {
        patterns: patterns
            .patterns()
            .map(|(name, template)| v1::ProjectTagPattern {
                name: name.to_string(),
                template: template.to_string(),
            })
            .collect(),
        default_name: patterns.default_explicit().map(ToString::to_string),
    }
}

/// Rejects invalid names or templates, repeated names, an empty list, and an unknown default.
pub fn decode_tag_patterns(
    patterns: v1::ProjectTagPatterns,
) -> Result<TagPatternSet, ProjectTagPatternsCodecError> {
    let count = patterns.patterns.len();
    let entries = patterns
        .patterns
        .into_iter()
        .map(|pattern| {
            Ok((
                TagPatternName::try_new(pattern.name).map_err(|_| ProjectTagPatternsCodecError)?,
                pattern
                    .template
                    .parse::<TagTemplate>()
                    .map_err(|_| ProjectTagPatternsCodecError)?,
            ))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let default = patterns
        .default_name
        .map(TagPatternName::try_new)
        .transpose()
        .map_err(|_| ProjectTagPatternsCodecError)?;
    let set = TagPatternSet::try_new(entries, default).map_err(|_| ProjectTagPatternsCodecError)?;
    if set.patterns().len() != count {
        return Err(ProjectTagPatternsCodecError);
    }
    Ok(set)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(name: &str, template: &str) -> v1::ProjectTagPattern {
        v1::ProjectTagPattern {
            name: name.into(),
            template: template.into(),
        }
    }

    #[test]
    fn tag_patterns_round_trip_with_their_default() {
        let message = v1::ProjectTagPatterns {
            patterns: vec![
                pattern("nightly", "nightly-{major}.{minor}.{patch}"),
                pattern("release", "v{major}.{minor}.{patch}"),
            ],
            default_name: Some("release".into()),
        };

        let decoded = decode_tag_patterns(message.clone()).unwrap();

        assert_eq!(encode_tag_patterns(&decoded), message);
    }

    #[test]
    fn invalid_tag_patterns_are_refused() {
        for message in [
            v1::ProjectTagPatterns::default(),
            v1::ProjectTagPatterns {
                patterns: vec![pattern("release", "v1")],
                default_name: None,
            },
            v1::ProjectTagPatterns {
                patterns: vec![pattern("two words", "v{major}")],
                default_name: None,
            },
            v1::ProjectTagPatterns {
                patterns: vec![
                    pattern("release", "v{major}"),
                    pattern("release", "r{major}"),
                ],
                default_name: None,
            },
            v1::ProjectTagPatterns {
                patterns: vec![pattern("release", "v{major}")],
                default_name: Some("nightly".into()),
            },
        ] {
            assert_eq!(
                decode_tag_patterns(message.clone()),
                Err(ProjectTagPatternsCodecError),
                "{message:?}"
            );
        }
    }
}
