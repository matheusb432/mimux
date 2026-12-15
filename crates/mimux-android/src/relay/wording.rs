//! The page's words in the browser's language. They come from the app's Brazilian Portuguese
//! translation, which also holds the page's own messages, so the page and the screens share each
//! wording the two show.

use std::{collections::HashMap, sync::OnceLock};

use crate::language::Language;

const PORTUGUESE_CATALOGUE: &str = include_str!("../../lang/pt_BR/LC_MESSAGES/mimux-android.po");

/// The messages the page shows, by their English text; `{}` stands for each value, in order.
pub mod message {
    pub const AWAKE: &str = "Awake";
    pub const ASLEEP_OR_OFF: &str = "Asleep or off";
    pub const CHECKING: &str = "Checking…";
    pub const UNKNOWN: &str = "Unknown";
    pub const WAKING: &str = "Waking";
    pub const DIDNT_WAKE: &str = "Didn't wake";
    pub const SINCE: &str = "Since {}";
    pub const WOKE_IN: &str = "Woke in {} s";
    pub const WAKE: &str = "Wake {}";
    pub const WAKING_USUALLY: &str = "Waking {}… usually about {} s";
    pub const NO_ANSWER_AFTER: &str = "No answer after {} min";
    pub const CHECK_PLUGGED_IN: &str =
        "Check that {} is plugged in and its network cable is connected, then try again.";
    pub const TRY_AGAIN: &str = "Try again";
    pub const PAGE_NOT_ON_HOME_WIFI: &str = "The phone is not on the home Wi-Fi";
    pub const PAGE_NOT_ON_HOME_WIFI_BODY: &str = "A computer wakes only from its own network. Connect the phone that serves this page to the home Wi-Fi to wake your computers.";
    pub const PAGE_NETWORK_UNKNOWN: &str = "The phone can't tell which network it is on";
    pub const PAGE_NETWORK_UNKNOWN_BODY: &str = "The phone doesn't let the app see the network's router, so the app can't check that a wake would reach your computers.";
    pub const PAGE_NO_COMPUTERS: &str = "No computers on the phone yet";
    pub const PAGE_NO_COMPUTERS_BODY: &str = "Connect the phone by USB to a computer that runs Mimux and install the app from there. The install adds your computers.";
    pub const PAGE_SERVED_BY: &str = "Served by the phone at home";
    pub const PAGE_SERVED_BY_BODY: &str = "It sends each wake on the home Wi-Fi.";
    pub const PAGE_UNANSWERED: &str =
        "The phone did not answer. The page tries again every few seconds.";
    pub const WAKE_REFUSED: &str = "The phone is not on the home Wi-Fi, so it sent nothing.";
    pub const WAKE_NOT_ASLEEP: &str = "{} is not asleep, so the phone sent nothing.";
    pub const WAKE_NO_SUCH_COMPUTER: &str = "The phone has no computer named {}.";
    pub const WAKE_TOO_MANY: &str = "Too many wake requests. Try again in {} s.";
    pub const WAKE_FOREIGN_ORIGIN: &str = "The phone takes wake requests only from its own page.";
    pub const FOREIGN_HOST: &str = "Open this page at the phone's tailnet address.";

    /// Every message above, for the check that each has its translation.
    #[cfg(test)]
    pub const ALL: [&str; 28] = [
        AWAKE,
        ASLEEP_OR_OFF,
        CHECKING,
        UNKNOWN,
        WAKING,
        DIDNT_WAKE,
        SINCE,
        WOKE_IN,
        WAKE,
        WAKING_USUALLY,
        NO_ANSWER_AFTER,
        CHECK_PLUGGED_IN,
        TRY_AGAIN,
        PAGE_NOT_ON_HOME_WIFI,
        PAGE_NOT_ON_HOME_WIFI_BODY,
        PAGE_NETWORK_UNKNOWN,
        PAGE_NETWORK_UNKNOWN_BODY,
        PAGE_NO_COMPUTERS,
        PAGE_NO_COMPUTERS_BODY,
        PAGE_SERVED_BY,
        PAGE_SERVED_BY_BODY,
        PAGE_UNANSWERED,
        WAKE_REFUSED,
        WAKE_NOT_ASLEEP,
        WAKE_NO_SUCH_COMPUTER,
        WAKE_TOO_MANY,
        WAKE_FOREIGN_ORIGIN,
        FOREIGN_HOST,
    ];
}

/// The page's words in one language.
#[derive(Clone, Copy, Debug)]
pub struct Wording {
    language: Language,
}

impl Wording {
    #[must_use]
    pub const fn new(language: Language) -> Self {
        Self { language }
    }

    #[must_use]
    pub const fn language(self) -> Language {
        self.language
    }

    /// The message in this language with each `{}` replaced by the next of `values`; a message
    /// with no translation shows in English.
    #[must_use]
    pub fn say(self, message: &str, values: &[&str]) -> String {
        let text = match self.language {
            Language::English => message,
            Language::BrazilianPortuguese => portuguese(message).unwrap_or(message),
        };
        let mut values = values.iter();
        let mut said = String::with_capacity(text.len());
        let mut pieces = text.split("{}");
        said.push_str(pieces.next().unwrap_or_default());
        for piece in pieces {
            said.push_str(values.next().copied().unwrap_or_default());
            said.push_str(piece);
        }
        said
    }
}

fn portuguese(message: &str) -> Option<&'static str> {
    static CATALOGUE: OnceLock<HashMap<String, String>> = OnceLock::new();
    CATALOGUE
        .get_or_init(|| parse_catalogue(PORTUGUESE_CATALOGUE))
        .get(message)
        .map(String::as_str)
}

/// The translations of a gettext catalogue by their source text, leaving out its header and any
/// message without a translation.
fn parse_catalogue(text: &str) -> HashMap<String, String> {
    enum Field {
        Id,
        Translation,
        Other,
    }
    let mut catalogue = HashMap::new();
    let mut id = String::new();
    let mut translation = String::new();
    let mut field = Field::Other;
    let mut finish = |id: &mut String, translation: &mut String| {
        if !id.is_empty() && !translation.is_empty() {
            catalogue.insert(std::mem::take(id), std::mem::take(translation));
        }
        id.clear();
        translation.clear();
    };
    for line in text.lines().map(str::trim) {
        if let Some(quoted) = line.strip_prefix("msgid ") {
            finish(&mut id, &mut translation);
            id.push_str(&unquote(quoted));
            field = Field::Id;
        } else if let Some(quoted) = line.strip_prefix("msgstr ") {
            translation.push_str(&unquote(quoted));
            field = Field::Translation;
        } else if line.starts_with('"') {
            match field {
                Field::Id => id.push_str(&unquote(line)),
                Field::Translation => translation.push_str(&unquote(line)),
                Field::Other => {}
            }
        } else {
            field = Field::Other;
        }
    }
    finish(&mut id, &mut translation);
    catalogue
}

/// A quoted catalogue string's text, with its escapes resolved.
fn unquote(quoted: &str) -> String {
    let inner = quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(quoted);
    let mut text = String::with_capacity(inner.len());
    let mut characters = inner.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            text.push(character);
            continue;
        }
        match characters.next() {
            Some('n') => text.push('\n'),
            Some('t') => text.push('\t'),
            Some(escaped) => text.push(escaped),
            None => {}
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{Wording, message, parse_catalogue};
    use crate::language::Language;

    #[test]
    fn every_message_of_the_page_has_its_brazilian_portuguese() {
        let portuguese = Wording::new(Language::BrazilianPortuguese);
        for message in message::ALL {
            assert_ne!(
                portuguese.say(message, &[]),
                message.replace("{}", ""),
                "{message}"
            );
        }
    }

    #[test]
    fn a_message_takes_its_values_in_order_in_either_language() {
        let values = ["tower", "30"];
        assert_eq!(
            Wording::new(Language::English).say(message::WAKING_USUALLY, &values),
            "Waking tower… usually about 30 s"
        );
        assert_eq!(
            Wording::new(Language::BrazilianPortuguese).say(message::WAKING_USUALLY, &values),
            "Acordando tower… costuma levar uns 30 s"
        );
    }

    #[test]
    fn the_catalogue_joins_continued_lines_resolves_escapes_and_skips_its_header() {
        let catalogue = parse_catalogue(
            "msgid \"\"\nmsgstr \"\"\n\"Language: pt_BR\\n\"\n\n# a note\nmsgid \"Say \\\"hi\\\"\"\nmsgstr \"\"\n\"Diga \"\n\"\\\"oi\\\"\"\n\nmsgid \"Untranslated\"\nmsgstr \"\"\n",
        );
        assert_eq!(catalogue.len(), 1, "{catalogue:?}");
        assert_eq!(catalogue["Say \"hi\""], "Diga \"oi\"");
    }
}
