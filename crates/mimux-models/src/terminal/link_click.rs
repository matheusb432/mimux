//! What a Ctrl+click on a terminal names, a web link, another URI, or a path on this machine, and
//! the command a configuration names to open such clicks in place of the platform's opener.

use std::{
    ffi::OsString,
    ops::Range,
    path::{Path, PathBuf},
};

use thiserror::Error;
use unicode_width::UnicodeWidthStr as _;
use url::Url;

use crate::files::AbsolutePath;

/// Tab stops in a clicked row's text fall every this many columns, as terminals place them.
const TAB_STOP_COLUMNS: usize = 8;
/// Bounds the words of an [`OpenLinkCommand`], program included.
const OPEN_LINK_COMMAND_WORDS_MAX: usize = 64;
/// Bounds each word of an [`OpenLinkCommand`].
const OPEN_LINK_COMMAND_WORD_BYTES_MAX: usize = 4096;

/// What the terminal showed under a Ctrl+click.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinkClick {
    /// The hyperlink a program attached to the cell (OSC 8), which opens in preference to the
    /// text.
    pub hyperlink: Option<String>,
    /// The text of the clicked row.
    pub line: String,
    /// The clicked cell's zero-based display column within `line`.
    pub column: u16,
}

/// Where the clicked terminal runs, which decides what a click may open on this machine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LinkClickOrigin {
    /// One of this machine's terminals, whose folder, when known, resolves relative paths.
    ThisMachine { folder: Option<AbsolutePath> },
    /// A terminal on another host, whose paths and `file:` links name that host's files, so only
    /// web links open.
    OtherHost,
}

/// What a click opens on this machine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LinkTarget {
    Uri(Url),
    /// A path on this machine, relative to this process's folder when the clicked terminal's
    /// folder was unknown; it may not exist.
    Path(PathBuf),
}

impl LinkClick {
    /// What the click opens: the hyperlink, else the web link, `file:` link, or path written
    /// under the clicked column, without a `:line` or `:line:column` after it, a path starting
    /// with `~/` resolved against `home` and another relative one against the terminal's folder.
    /// From another host only web links open.
    #[must_use]
    pub fn target(&self, origin: &LinkClickOrigin, home: Option<&Path>) -> Option<LinkTarget> {
        let web_only = matches!(origin, LinkClickOrigin::OtherHost);
        if let Some(hyperlink) = self.hyperlink.as_deref().filter(|link| !link.is_empty()) {
            let url = Url::parse(hyperlink).ok()?;
            return (!web_only || is_web(&url)).then_some(LinkTarget::Uri(url));
        }
        let reference = reference_at(&self.line, usize::from(self.column))?;
        if let Ok(url) = Url::parse(reference)
            && (is_web(&url) || (!web_only && url.scheme() == "file"))
        {
            return Some(LinkTarget::Uri(url));
        }
        let LinkClickOrigin::ThisMachine { folder } = origin else {
            return None;
        };
        let reference = without_location(reference);
        let path = match reference.strip_prefix("~/") {
            Some(beneath_home) => home?.join(beneath_home),
            None => match folder {
                Some(folder) => folder.as_path().join(reference),
                None => PathBuf::from(reference),
            },
        };
        Some(LinkTarget::Path(path))
    }
}

fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

/// The link-shaped text covering display `column` of `line`: a run without whitespace, angle
/// brackets, quotes, or backticks, less opening brackets before it and sentence punctuation and
/// unmatched closing brackets after it.
fn reference_at(line: &str, column: usize) -> Option<&str> {
    runs(line).find_map(|run| {
        let text = &line[run.clone()];
        let trimmed = trim_punctuation(text);
        let start = run.start + text.len() - text.trim_start_matches(['(', '[', '{']).len();
        let end = start + trimmed.len();
        let columns = display_width(&line[..start])..display_width(&line[..end]);
        (!trimmed.is_empty() && columns.contains(&column)).then_some(trimmed)
    })
}

/// The byte ranges of `line`'s runs between whitespace, angle brackets, quotes, and backticks.
fn runs(line: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let is_separator = |character: char| character.is_whitespace() || "<>\"'`".contains(character);
    let mut start = None;
    line.char_indices()
        .chain([(line.len(), ' ')])
        .filter_map(
            move |(index, character)| match (start, is_separator(character)) {
                (None, false) => {
                    start = Some(index);
                    None
                }
                (Some(run_start), true) => {
                    start = None;
                    Some(run_start..index)
                }
                _ => None,
            },
        )
}

/// How many columns `text` takes, with each tab reaching the next tab stop.
fn display_width(text: &str) -> usize {
    text.split_inclusive('\t')
        .fold(0, |width, part| match part.strip_suffix('\t') {
            Some(before_tab) => {
                let width = width + before_tab.width();
                width + TAB_STOP_COLUMNS - width % TAB_STOP_COLUMNS
            }
            None => width + part.width(),
        })
}

fn trim_punctuation(reference: &str) -> &str {
    let mut reference = reference.trim_start_matches(['(', '[', '{']);
    loop {
        let trimmed = reference.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if trimmed.len() != reference.len() {
            reference = trimmed;
            continue;
        }
        let Some(last) = reference.chars().last() else {
            return reference;
        };
        let open = match last {
            ')' => '(',
            ']' => '[',
            '}' => '{',
            _ => return reference,
        };
        if reference.matches(last).count() <= reference.matches(open).count() {
            return reference;
        }
        reference = &reference[..reference.len() - last.len_utf8()];
    }
}

/// `reference` without the `:line` or `:line:column` compilers and grep print after a path.
fn without_location(reference: &str) -> &str {
    let mut path = reference;
    for _ in 0..2 {
        match path.rsplit_once(':') {
            Some((before, number))
                if !before.is_empty()
                    && !number.is_empty()
                    && number.bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                path = before;
            }
            _ => break,
        }
    }
    path
}

/// A command that opens Ctrl+clicked links in place of the platform's opener: a program, by name
/// on `PATH` or by path, and the arguments that come before the click's
/// [options](Self::arguments_for).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenLinkCommand {
    program: String,
    arguments: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Error)]
#[error(
    "an open-link command is a program and its arguments, at most {OPEN_LINK_COMMAND_WORDS_MAX} \
     words of up to {OPEN_LINK_COMMAND_WORD_BYTES_MAX} bytes without NUL, the program not empty"
)]
pub struct OpenLinkCommandError;

impl OpenLinkCommand {
    /// The command `words` spell, the program first.
    pub fn try_new(words: Vec<String>) -> Result<Self, OpenLinkCommandError> {
        let is_word =
            |word: &String| word.len() <= OPEN_LINK_COMMAND_WORD_BYTES_MAX && !word.contains('\0');
        if words.len() > OPEN_LINK_COMMAND_WORDS_MAX || !words.iter().all(is_word) {
            return Err(OpenLinkCommandError);
        }
        let mut words = words.into_iter();
        let program = words
            .next()
            .filter(|program| !program.is_empty())
            .ok_or(OpenLinkCommandError)?;
        Ok(Self {
            program,
            arguments: words.collect(),
        })
    }

    #[must_use]
    pub fn program(&self) -> &str {
        &self.program
    }

    /// The command's own arguments, then the click's options, each option and its value in one
    /// argument so a value starting with a dash stays a value: `--hyperlink=` when a program
    /// attached one, `--line=`, `--column=`, then `--directory=` for a terminal on this machine
    /// whose folder is known, or `--web-only` for one on another host.
    #[must_use]
    pub fn arguments_for(&self, click: &LinkClick, origin: &LinkClickOrigin) -> Vec<OsString> {
        let mut arguments: Vec<OsString> = self.arguments.iter().map(OsString::from).collect();
        if let Some(hyperlink) = &click.hyperlink {
            arguments.push(format!("--hyperlink={hyperlink}").into());
        }
        arguments.push(format!("--line={}", click.line).into());
        arguments.push(format!("--column={}", click.column).into());
        match origin {
            LinkClickOrigin::ThisMachine {
                folder: Some(folder),
            } => {
                let mut directory = OsString::from("--directory=");
                directory.push(folder.as_path());
                arguments.push(directory);
            }
            LinkClickOrigin::ThisMachine { folder: None } => {}
            LinkClickOrigin::OtherHost => arguments.push("--web-only".into()),
        }
        arguments
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(path: &str) -> AbsolutePath {
        AbsolutePath::try_new(PathBuf::from(path)).unwrap()
    }

    fn click(line: &str, column: u16) -> LinkClick {
        LinkClick {
            hyperlink: None,
            line: line.to_owned(),
            column,
        }
    }

    fn here(folder_path: &str) -> LinkClickOrigin {
        LinkClickOrigin::ThisMachine {
            folder: Some(folder(folder_path)),
        }
    }

    fn uri(text: &str) -> LinkTarget {
        LinkTarget::Uri(Url::parse(text).unwrap())
    }

    fn path(text: &str) -> LinkTarget {
        LinkTarget::Path(PathBuf::from(text))
    }

    #[test]
    fn relative_paths_resolve_against_the_terminals_folder_and_home() {
        let home = Path::new("/home/ana");
        let line = "edit src/lib.rs, ../notes.md and ~/todo.txt or /etc/hosts.";
        let target = |column| click(line, column).target(&here("/w/app"), Some(home));
        assert_eq!(target(7), Some(path("/w/app/src/lib.rs")));
        assert_eq!(target(17), Some(path("/w/app/../notes.md")));
        assert_eq!(target(34), Some(path("/home/ana/todo.txt")));
        assert_eq!(target(51), Some(path("/etc/hosts")));
        assert_eq!(target(4), None, "the space after a word");

        let unknown_folder = LinkClickOrigin::ThisMachine { folder: None };
        assert_eq!(
            click(line, 7).target(&unknown_folder, Some(home)),
            Some(path("src/lib.rs"))
        );
        assert_eq!(click(line, 34).target(&unknown_folder, None), None);
    }

    #[test]
    fn web_and_file_links_open_as_uris_without_their_surrounding_punctuation() {
        let line = "(see https://example.com/a_(b), and file:///tmp/x.txt!)";
        let target = |column| click(line, column).target(&here("/w"), None);
        assert_eq!(target(10), Some(uri("https://example.com/a_(b)")));
        assert_eq!(target(40), Some(uri("file:///tmp/x.txt")));
        assert_eq!(target(1), Some(path("/w/see")));
    }

    #[test]
    fn paths_leave_out_locations_backticks_and_trailing_colons_or_question_marks() {
        let target = |line: &str, column| click(line, column).target(&here("/w"), None);
        assert_eq!(
            target("  --> src/main.rs:12:5", 8),
            Some(path("/w/src/main.rs"))
        );
        assert_eq!(
            target("src/main.rs:12: fn main", 3),
            Some(path("/w/src/main.rs"))
        );
        assert_eq!(target("see `docs/a.md`?", 6), Some(path("/w/docs/a.md")));
        assert_eq!(
            target("in src/a:b.rs: here", 5),
            Some(path("/w/src/a:b.rs"))
        );
        assert_eq!(
            target("is https://example.com/a?", 5),
            Some(uri("https://example.com/a"))
        );
        assert_eq!(
            target("at http://localhost:8080", 5),
            Some(uri("http://localhost:8080"))
        );
    }

    #[test]
    fn columns_count_wide_characters_and_tab_stops() {
        assert_eq!(
            click("界界 a.rs", 5).target(&here("/w"), None),
            Some(path("/w/a.rs"))
        );
        assert_eq!(
            click("\tb.rs", 8).target(&here("/w"), None),
            Some(path("/w/b.rs"))
        );
        assert_eq!(click("\tb.rs", 3).target(&here("/w"), None), None);
        assert_eq!(click("a.rs", 400).target(&here("/w"), None), None);
    }

    #[test]
    fn a_hyperlink_opens_in_preference_to_the_text() {
        let linked = LinkClick {
            hyperlink: Some("https://example.com/doc".to_owned()),
            ..click("src/lib.rs", 2)
        };
        assert_eq!(
            linked.target(&here("/w"), None),
            Some(uri("https://example.com/doc"))
        );
        let file = LinkClick {
            hyperlink: Some("file:///w/a.rs".to_owned()),
            ..click("", 0)
        };
        assert_eq!(file.target(&here("/w"), None), Some(uri("file:///w/a.rs")));
        let invalid = LinkClick {
            hyperlink: Some("not a link".to_owned()),
            ..click("src/lib.rs", 2)
        };
        assert_eq!(invalid.target(&here("/w"), None), None);
    }

    #[test]
    fn another_hosts_clicks_open_only_web_links() {
        let other = LinkClickOrigin::OtherHost;
        let line = "https://example.com file:///etc/hosts src/lib.rs ~/a.md";
        let target = |column| click(line, column).target(&other, Some(Path::new("/home/ana")));
        assert_eq!(target(3), Some(uri("https://example.com")));
        for column in [25, 40, 52] {
            assert_eq!(target(column), None, "{column}");
        }
        let file = LinkClick {
            hyperlink: Some("file:///etc/hosts".to_owned()),
            ..click("", 0)
        };
        assert_eq!(file.target(&other, None), None);
    }

    #[test]
    fn a_command_takes_its_own_arguments_then_the_clicks_options() {
        let command =
            OpenLinkCommand::try_new(vec!["opener".to_owned(), "links".to_owned()]).unwrap();
        assert_eq!(command.program(), "opener");
        let click = LinkClick {
            hyperlink: Some("https://example.com/a b".to_owned()),
            line: "--not an option src/lib.rs".to_owned(),
            column: 17,
        };
        assert_eq!(
            command.arguments_for(&click, &here("/w/src")),
            [
                "links",
                "--hyperlink=https://example.com/a b",
                "--line=--not an option src/lib.rs",
                "--column=17",
                "--directory=/w/src",
            ]
        );
        let plain = LinkClick {
            hyperlink: None,
            ..click
        };
        assert_eq!(
            command.arguments_for(&plain, &LinkClickOrigin::ThisMachine { folder: None }),
            ["links", "--line=--not an option src/lib.rs", "--column=17"]
        );
        assert_eq!(
            command.arguments_for(&plain, &LinkClickOrigin::OtherHost),
            [
                "links",
                "--line=--not an option src/lib.rs",
                "--column=17",
                "--web-only",
            ]
        );
    }

    #[test]
    fn a_command_needs_a_program_and_bounded_words() {
        let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
        assert!(OpenLinkCommand::try_new(words(&["opener"])).is_ok());
        for invalid in [
            words(&[]),
            words(&["", "links"]),
            words(&["opener", "a\0b"]),
            vec!["x".repeat(OPEN_LINK_COMMAND_WORD_BYTES_MAX + 1)],
            vec!["opener".to_owned(); OPEN_LINK_COMMAND_WORDS_MAX + 1],
        ] {
            assert_eq!(
                OpenLinkCommand::try_new(invalid.clone()),
                Err(OpenLinkCommandError),
                "{invalid:?}"
            );
        }
    }
}
