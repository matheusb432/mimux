//! Inline text with character-accurate search-match emphasis.

use std::collections::BTreeSet;

use leptos::prelude::*;

#[derive(Debug, Eq, PartialEq)]
struct Segment {
    text: String,
    matched: bool,
}

/// Highlights selected Unicode character offsets without changing the source text.
#[component]
pub fn HighlightedText(
    #[prop(into)] text: String,
    #[prop(optional)] indices: Vec<usize>,
    #[prop(optional, into)] match_test_id: String,
) -> impl IntoView {
    let match_test_id = (!match_test_id.is_empty()).then_some(match_test_id);
    segments(text, indices)
        .into_iter()
        .map(|segment| {
            if segment.matched {
                view! {
                    <mark
                        data-testid=match_test_id.clone()
                        class="rounded-sm bg-accent/20 font-semibold text-inherit"
                    >
                        {segment.text}
                    </mark>
                }
                .into_any()
            } else {
                segment.text.into_any()
            }
        })
        .collect_view()
}

fn segments(text: String, indices: Vec<usize>) -> Vec<Segment> {
    let text = text.into_boxed_str();
    let matched = indices.into_iter().collect::<BTreeSet<_>>();
    let mut segments: Vec<Segment> = Vec::new();
    for (index, character) in text.chars().enumerate() {
        let is_matched = matched.contains(&index);
        if let Some(segment) = segments.last_mut()
            && segment.matched == is_matched
        {
            segment.text.push(character);
        } else {
            segments.push(Segment {
                text: character.to_string(),
                matched: is_matched,
            });
        }
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_unicode_character_offsets_without_slicing_bytes() {
        assert_eq!(
            segments("você.md".to_owned(), vec![0, 3, 4]),
            vec![
                Segment {
                    text: "v".to_owned(),
                    matched: true,
                },
                Segment {
                    text: "oc".to_owned(),
                    matched: false,
                },
                Segment {
                    text: "ê.".to_owned(),
                    matched: true,
                },
                Segment {
                    text: "md".to_owned(),
                    matched: false,
                },
            ],
        );
    }
}
