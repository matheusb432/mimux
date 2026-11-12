use unicode_properties::{EmojiStatus, UnicodeEmoji};

const TEXT_SELECTOR: char = '\u{FE0E}';
const ZERO_WIDTH_JOINER: char = '\u{200D}';

/// Asks for the text glyph of each emoji whose default presentation is text, such as the `✳`
/// that Claude Code leads its title with, which iOS otherwise draws as color emoji. Emoji
/// sequences and explicit presentation requests stay as written.
pub(crate) fn request_text_presentation(text: &str) -> String {
    let mut presented = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    let mut previous = None;
    while let Some(character) = characters.next() {
        presented.push(character);
        if presents_as_text_by_default(character)
            && previous != Some(ZERO_WIDTH_JOINER)
            && characters.peek().is_none_or(|next| !extends_emoji(*next))
        {
            presented.push(TEXT_SELECTOR);
        }
        previous = Some(character);
    }
    presented
}

fn presents_as_text_by_default(character: char) -> bool {
    matches!(
        character.emoji_status(),
        EmojiStatus::EmojiOther | EmojiStatus::EmojiModifierBase
    )
}

/// Selectors, joiners, skin tones, keycaps, and tags; ASCII components such as digits only
/// start keycaps. `UnicodeEmoji::is_emoji_component` omits the joiner, the emoji selector, and
/// tags, which are components without being emoji.
fn extends_emoji(character: char) -> bool {
    character == TEXT_SELECTOR
        || (!character.is_ascii()
            && matches!(
                character.emoji_status(),
                EmojiStatus::NonEmojiButEmojiComponent
                    | EmojiStatus::EmojiPresentationAndEmojiComponent
                    | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
                    | EmojiStatus::EmojiOtherAndEmojiComponent
            ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_default_emoji_request_their_text_glyph() {
        assert_eq!(
            request_text_presentation("\u{2733} Fix bug"),
            "\u{2733}\u{FE0E} Fix bug"
        );
        assert_eq!(
            request_text_presentation("done \u{2714}"),
            "done \u{2714}\u{FE0E}"
        );
    }

    #[test]
    fn other_text_and_emoji_sequences_stay_as_written() {
        for text in [
            "\u{2802} Fix bug",
            "#1 * 2",
            "\u{1F525} build",
            "\u{2733}\u{FE0F} explicit emoji",
            "\u{2733}\u{FE0E} explicit text",
            "\u{270C}\u{1F3FD} skin tone",
            "\u{1F441}\u{200D}\u{1F5E8} joined",
        ] {
            assert_eq!(request_text_presentation(text), text);
        }
    }
}
