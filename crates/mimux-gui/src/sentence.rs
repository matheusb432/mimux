//! Text that the window shows as a sentence of its own, such as an error message on a card.

/// `message` with its first letter capitalized, as a sentence of its own shows an error.
#[must_use]
pub fn capitalized(message: &str) -> String {
    let mut characters = message.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_letter_changes_however_many_letters_it_becomes() {
        assert_eq!(
            capitalized("connection refused: os error 111"),
            "Connection refused: os error 111"
        );
        assert_eq!(capitalized("ßtraße"), "SStraße");
        assert_eq!(capitalized(""), "");
    }
}
