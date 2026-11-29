//! What a panic's message tells the box: its words and where it happened, without data it quotes.

use std::fmt::Write as _;

use mimux_models::connections::client_event::ClientEventText;

/// How many trailing components of a panic's source path the text keeps, such as
/// `views/terminal/terminal_view.rs`.
const LOCATION_COMPONENTS_MAX: usize = 3;

/// A panic's message as the panic left it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PanicMessage<'a> {
    /// Text the program holds, which no data of the page made.
    Fixed(&'a str),
    /// Text the panic formatted, which may quote the page's data.
    Formatted(&'a str),
}

/// A panic's location and message. A formatted message's spans between backticks read as `…`:
/// Rust's own messages quote data that way, such as the string a slice cut, which could hold a
/// terminal's text.
pub(crate) fn panic_text(
    message: Option<PanicMessage<'_>>,
    location: Option<(&str, u32, u32)>,
) -> ClientEventText {
    let mut text = String::new();
    if let Some((file, line, column)) = location {
        let components = file.split('/').collect::<Vec<_>>();
        let kept = components.len().saturating_sub(LOCATION_COMPONENTS_MAX);
        let _ = write!(text, "{}:{line}:{column}: ", components[kept..].join("/"));
    }
    match message {
        Some(PanicMessage::Fixed(message)) => text.push_str(message),
        Some(PanicMessage::Formatted(message)) => {
            for (index, part) in message.split('`').enumerate() {
                text.push_str(if index % 2 == 0 { part } else { "`…`" });
            }
        }
        None => text.push_str("panicked"),
    }
    ClientEventText::cut(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatted_messages_leave_out_what_they_quote_and_the_location_leads() {
        assert_eq!(
            panic_text(
                Some(PanicMessage::Formatted(
                    "byte index 5 is not a char boundary; it is inside 'é' (bytes 4..6) of `secret`"
                )),
                Some((
                    "/home/user/.cargo/registry/src/index/leptos-0.8/src/owner.rs",
                    12,
                    7
                )),
            )
            .as_str(),
            "leptos-0.8/src/owner.rs:12:7: byte index 5 is not a char boundary; it is inside 'é' \
             (bytes 4..6) of `…`"
        );
        assert_eq!(
            panic_text(Some(PanicMessage::Formatted("unclosed `tail")), None).as_str(),
            "unclosed `…`"
        );
    }

    #[test]
    fn fixed_messages_stay_whole() {
        assert_eq!(
            panic_text(
                Some(PanicMessage::Fixed(
                    "called `Option::unwrap()` on a `None` value"
                )),
                Some(("crates/mimux-browser/src/main.rs", 3, 1)),
            )
            .as_str(),
            "mimux-browser/src/main.rs:3:1: called `Option::unwrap()` on a `None` value"
        );
        assert_eq!(panic_text(None, None).as_str(), "panicked");
    }
}
