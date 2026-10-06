/// Escapes a path the way terminals insert dropped files, so shells and agents read one argument.
pub(in crate::views::terminal) fn shell_escaped_path(path: &str) -> String {
    const SHELL_SPECIAL_CHARACTERS: &str = " \t\\'\"$`*?[]{}()<>|&;!#";

    let mut escaped = String::with_capacity(path.len());
    for character in path.chars() {
        if SHELL_SPECIAL_CHARACTERS.contains(character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::shell_escaped_path;

    #[test]
    fn shell_escaped_path_escapes_only_shell_special_characters() {
        assert_eq!(
            shell_escaped_path("/srv/demo/.uploads/notes-v2_final.md"),
            "/srv/demo/.uploads/notes-v2_final.md"
        );
        assert_eq!(
            shell_escaped_path("/srv/demo/.uploads/photo (2).png"),
            r"/srv/demo/.uploads/photo\ \(2\).png"
        );
        assert_eq!(
            shell_escaped_path("/srv/demo/it's $HOME & more.txt"),
            r"/srv/demo/it\'s\ \$HOME\ \&\ more.txt"
        );
    }
}
