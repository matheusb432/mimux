//! Pure mapping of client messages to the keystroke bytes injected into the
//! session pty. The client speaks semantic `ClientMsg`; the server translates
//! to bytes here (server-side keymap). No I/O.

/// Keystroke bytes for a named command intent, or `None` if unknown.
/// Mirrors the mockup's command menu: Interrupt = Esc, Close = Ctrl-C.
pub fn intent_bytes(id: &str) -> Option<&'static [u8]> {
    match id {
        "interrupt" => Some(b"\x1b"),
        "close" => Some(b"\x03"),
        "enter" => Some(b"\r"),
        _ => None,
    }
}

/// Bytes for a composer message: the text followed by Enter.
pub fn send_keystrokes(text: &str) -> Vec<u8> {
    let mut v = text.as_bytes().to_vec();
    v.push(b'\r');
    v
}

/// Best-effort bytes for a structured-prompt answer. Refined in R6 when the
/// client renders `input_request` natively; for now prefer explicit `text`,
/// else the first selected label, then Enter.
pub fn answer_keystrokes(selected: &[String], text: Option<&str>) -> Vec<u8> {
    let body = text
        .map(str::to_string)
        .or_else(|| selected.first().cloned())
        .unwrap_or_default();
    send_keystrokes(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_intents_map_to_control_bytes() {
        assert_eq!(intent_bytes("interrupt"), Some(&b"\x1b"[..])); // Esc
        assert_eq!(intent_bytes("close"), Some(&b"\x03"[..]));     // Ctrl-C
        assert_eq!(intent_bytes("enter"), Some(&b"\r"[..]));
    }

    #[test]
    fn unknown_intent_is_none() {
        assert_eq!(intent_bytes("frobnicate"), None);
    }

    #[test]
    fn send_appends_carriage_return() {
        assert_eq!(send_keystrokes("hello"), b"hello\r".to_vec());
        assert_eq!(send_keystrokes(""), b"\r".to_vec());
    }

    #[test]
    fn answer_prefers_text_then_first_selected_then_empty() {
        assert_eq!(answer_keystrokes(&[], Some("yes")), b"yes\r".to_vec());
        assert_eq!(
            answer_keystrokes(&["Tabs".to_string(), "Spaces".to_string()], None),
            b"Tabs\r".to_vec()
        );
        assert_eq!(answer_keystrokes(&[], None), b"\r".to_vec());
    }
}
