use std::borrow::Cow;

/// `word` as one POSIX shell word: bare when it holds only characters no common shell treats
/// specially, else in single quotes with each `'` written as `'\''`.
#[must_use]
pub fn shell_word(word: &str) -> Cow<'_, str> {
    let is_plain = !word.is_empty()
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_./:,+@".contains(&byte));
    if is_plain {
        Cow::Borrowed(word)
    } else {
        Cow::Owned(format!("'{}'", word.replace('\'', r"'\''")))
    }
}

/// `words` as one POSIX shell line: each quoted by [`shell_word`], separated by spaces.
#[must_use]
pub fn shell_words(words: &[String]) -> String {
    words
        .iter()
        .map(|word| shell_word(word))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_stay_bare_when_plain_and_single_quoted_otherwise() {
        for plain in [
            "pwf",
            "MUX-0367,MUX-0368",
            "-w:w",
            "/home/ana/.claude-alt",
            "gpt-5.1",
        ] {
            assert_eq!(shell_word(plain), plain);
        }
        for (word, quoted) in [
            ("", "''"),
            ("fix the bug", "'fix the bug'"),
            ("it's", r"'it'\''s'"),
            ("$HOME `id` $(id)", "'$HOME `id` $(id)'"),
            ("a;b|c&d>e", "'a;b|c&d>e'"),
            ("~/x", "'~/x'"),
            ("*.rs", "'*.rs'"),
            ("=ls", "'=ls'"),
            ("%1", "'%1'"),
            ("!!", "'!!'"),
            ("é", "'é'"),
            ("'", r"''\'''"),
        ] {
            assert_eq!(shell_word(word), quoted, "{word:?}");
        }
    }
}
