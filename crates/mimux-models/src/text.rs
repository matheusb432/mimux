pub(crate) fn trim(value: &mut String) {
    let end = value.trim_end().len();
    value.truncate(end);
    let start = value.len() - value.trim_start().len();
    value.drain(..start);
}

const TEXT_TRUNCATION_SUFFIX: char = '\u{2026}';

/// Replaces control characters with spaces, collapses whitespace, and truncates the text to
/// `chars_max` characters, ending a truncated text with an ellipsis.
pub(crate) fn printable_text(raw: &str, chars_max: usize) -> Option<String> {
    let mut text = String::new();
    let mut characters_count = 0;
    let mut space_pending = false;
    for character in raw.chars() {
        if character.is_whitespace() || character.is_control() {
            space_pending = !text.is_empty();
            continue;
        }
        if text.is_empty() {
            let bytes_initial = chars_max.saturating_add(TEXT_TRUNCATION_SUFFIX.len_utf8() - 1);
            text.reserve(raw.len().min(bytes_initial));
        }
        for character in space_pending
            .then_some(' ')
            .into_iter()
            .chain(Some(character))
        {
            if characters_count == chars_max {
                text.pop();
                text.truncate(text.trim_end().len());
                text.push(TEXT_TRUNCATION_SUFFIX);
                return Some(text);
            }
            text.push(character);
            characters_count += 1;
        }
        space_pending = false;
    }
    (!text.is_empty()).then_some(text)
}

/// Defines `$name`, text that [`printable_text`] keeps within `$chars_max` characters, and
/// `$error`, which refuses other text.
macro_rules! bounded_text {
    ($(#[$meta:meta])* $name:ident, $error:ident, $chars_max:expr, $message:literal) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Eq, Hash, PartialEq)]
        pub struct $name(String);

        impl $name {
            /// Returns `None` when the text has nothing printable.
            #[must_use]
            pub fn from_text(raw: &str) -> Option<Self> {
                $crate::text::printable_text(raw, $chars_max).map(Self)
            }

            /// Accepts only text that [`Self::from_text`] would keep unchanged.
            pub fn try_new(value: String) -> Result<Self, $error> {
                match Self::from_text(&value) {
                    Some(text) if text.0 == value => Ok(text),
                    _ => Err($error),
                }
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        #[derive(Clone, Copy, Debug, ::thiserror::Error, Eq, PartialEq)]
        #[error($message)]
        pub struct $error;
    };
}

pub(crate) use bounded_text;
