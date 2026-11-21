//! Reading a pairing code from clipboard text.

use mimux_models::connections::{ConnectionOrigin, PairingCredential, parse_pairing_url};

/// Digits in the pairing code `mimux pair` prints.
const PAIRING_CODE_DIGITS: usize = 6;

/// What clipboard text offers the pairing form of the box that served the page.
#[derive(Debug)]
pub(super) enum PastedPairing {
    /// A code for the page's box, pasted alone or inside that box's pairing link.
    Code(PairingCredential),
    /// A pairing link for another box, whose code the page's box would reject.
    OtherOrigin(ConnectionOrigin),
    NoCode,
}

impl PastedPairing {
    pub(super) fn from_text(text: &str, page: &ConnectionOrigin) -> Self {
        let text = text.trim();
        if let Some(code) = bare_pairing_code(text) {
            return Self::Code(code);
        }
        match parse_pairing_url(text) {
            Ok((origin, code)) if origin == *page => Self::Code(code),
            Ok((origin, _)) => Self::OtherOrigin(origin),
            Err(_) => Self::NoCode,
        }
    }
}

/// Accepts six digits alone, so other clipboard text, such as a password, is never sent as a code.
fn bare_pairing_code(text: &str) -> Option<PairingCredential> {
    (text.len() == PAIRING_CODE_DIGITS && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| PairingCredential::parse(text.to_owned()).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::ConnectionOrigin;

    use super::PastedPairing;

    fn page() -> ConnectionOrigin {
        ConnectionOrigin::parse("https://desk.tailnet.ts.net").unwrap()
    }

    fn code(pasted: &PastedPairing) -> Option<&str> {
        match pasted {
            PastedPairing::Code(code) => Some(code.expose()),
            PastedPairing::OtherOrigin(_) | PastedPairing::NoCode => None,
        }
    }

    #[test]
    fn a_bare_code_is_taken_with_surrounding_whitespace_trimmed() {
        let pasted = PastedPairing::from_text(" 123456\n", &page());

        assert_eq!(code(&pasted), Some("123456"));
    }

    #[test]
    fn the_page_boxs_pairing_link_gives_its_code() {
        let pasted = PastedPairing::from_text("https://desk.tailnet.ts.net/#pair=654321", &page());

        assert_eq!(code(&pasted), Some("654321"));
    }

    #[test]
    fn another_boxs_pairing_link_names_that_box_instead_of_pairing() {
        let pasted =
            PastedPairing::from_text("https://laptop.tailnet.ts.net/#pair=654321", &page());

        assert!(
            matches!(&pasted, PastedPairing::OtherOrigin(origin) if origin.as_str() == "https://laptop.tailnet.ts.net"),
            "{pasted:?}"
        );
    }

    #[test]
    fn text_without_a_code_offers_none() {
        for text in [
            "",
            "12345",
            "1234567",
            "12 34 56",
            "abcdef",
            "https://desk.tailnet.ts.net/",
            "https://desk.tailnet.ts.net/#setup=123456",
            "https://desk.tailnet.ts.net/#pair=12ab56",
            "a long password copied by mistake",
        ] {
            let pasted = PastedPairing::from_text(text, &page());

            assert!(
                matches!(pasted, PastedPairing::NoCode),
                "{text:?} gave {pasted:?}"
            );
        }
    }
}
