use std::{cell::RefCell, sync::OnceLock};

use tree_sitter::Language;
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};

use crate::{SyntaxLanguage, SyntaxToken, SyntaxTokenClass};

/// Why a source could not be highlighted; the source itself stays usable.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HighlightError {
    #[error("{grammar} highlight query is invalid: {message}")]
    InvalidQuery {
        grammar: &'static str,
        message: String,
    },
    #[error("syntax highlighting failed: {message}")]
    Engine { message: String },
}

impl HighlightError {
    fn engine(message: impl Into<String>) -> Self {
        Self::Engine {
            message: message.into(),
        }
    }
}

/// Classifies `source` with the grammar for `language`.
///
/// Parsing is best-effort: malformed source keeps the captures Tree-sitter
/// can still recognize. Plain identifiers and punctuation receive no token.
/// Work grows with the source length, so callers bound its size.
pub fn highlight(
    language: SyntaxLanguage,
    source: &str,
) -> Result<Vec<SyntaxToken>, HighlightError> {
    if source.is_empty() {
        return Ok(Vec::new());
    }

    let configurations = configurations();
    let configuration = configurations.for_language(language)?;
    let injection_error = RefCell::new(None);
    let mut highlighter = Highlighter::new();
    let events =
        highlighter
            .highlight(configuration, source.as_bytes(), None, None, |injection| {
                match configurations.for_injection(injection) {
                    Ok(configuration) => configuration,
                    Err(error) => {
                        injection_error.borrow_mut().get_or_insert(error);
                        None
                    }
                }
            })
            .map_err(|error| HighlightError::engine(error.to_string()))?;

    let mut classes = Vec::new();
    let mut tokens = Vec::new();
    for event in events {
        match event.map_err(|error| HighlightError::engine(error.to_string()))? {
            HighlightEvent::HighlightStart(highlight) => {
                let Some(&(_, class)) = HIGHLIGHT_CLASSES.get(highlight.0) else {
                    return Err(HighlightError::engine(format!(
                        "highlight index {} is out of bounds",
                        highlight.0
                    )));
                };
                classes.push(class);
            }
            HighlightEvent::HighlightEnd => {
                if classes.pop().is_none() {
                    return Err(HighlightError::engine(
                        "highlight event ended without a matching start",
                    ));
                }
            }
            HighlightEvent::Source { start, end } => {
                if let Some(&Some(class)) = classes.last() {
                    push_token(&mut tokens, start, end, class);
                }
            }
        }
    }

    if !classes.is_empty() {
        return Err(HighlightError::engine(
            "highlight event stream ended with open captures",
        ));
    }
    if let Some(error) = injection_error.into_inner() {
        return Err(error);
    }
    Ok(tokens)
}

fn push_token(tokens: &mut Vec<SyntaxToken>, start: usize, end: usize, class: SyntaxTokenClass) {
    if start == end {
        return;
    }
    match tokens.last_mut() {
        Some(last) if last.byte_end() == start && last.class() == class => {
            *last = SyntaxToken::new(last.byte_start(), end, class);
        }
        _ => tokens.push(SyntaxToken::new(start, end, class)),
    }
}

type CachedConfiguration = OnceLock<Result<HighlightConfiguration, HighlightError>>;

/// Lazily built configurations, so a request pays only for the grammars it reaches.
struct Configurations {
    languages: [CachedConfiguration; SyntaxLanguage::ALL.len()],
    markdown_inline: CachedConfiguration,
}

impl Configurations {
    const fn new() -> Self {
        Self {
            languages: [const { OnceLock::new() }; SyntaxLanguage::ALL.len()],
            markdown_inline: OnceLock::new(),
        }
    }

    fn for_language(
        &self,
        language: SyntaxLanguage,
    ) -> Result<&HighlightConfiguration, HighlightError> {
        self.languages[language as usize]
            .get_or_init(|| language_configuration(language))
            .as_ref()
            .map_err(Clone::clone)
    }

    fn for_injection(&self, name: &str) -> Result<Option<&HighlightConfiguration>, HighlightError> {
        if name.eq_ignore_ascii_case("markdown_inline") {
            return self
                .markdown_inline
                .get_or_init(markdown_inline_configuration)
                .as_ref()
                .map(Some)
                .map_err(Clone::clone);
        }
        SyntaxLanguage::from_injection_name(name)
            .map(|language| self.for_language(language))
            .transpose()
    }
}

fn configurations() -> &'static Configurations {
    static CONFIGURATIONS: Configurations = Configurations::new();
    &CONFIGURATIONS
}

#[expect(
    clippy::too_many_lines,
    reason = "one flat arm per compiled grammar keeps each query composition visible"
)]
fn language_configuration(
    language: SyntaxLanguage,
) -> Result<HighlightConfiguration, HighlightError> {
    // Derived grammars extend their base queries; Tree-sitter lets later patterns override earlier
    // ones.
    let javascript_highlights = || {
        [
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
        ]
        .join("\n")
    };
    let typescript_locals = || {
        [
            tree_sitter_javascript::LOCALS_QUERY,
            tree_sitter_typescript::LOCALS_QUERY,
        ]
        .join("\n")
    };
    match language {
        SyntaxLanguage::Bash => configuration(
            tree_sitter_bash::LANGUAGE.into(),
            "bash",
            tree_sitter_bash::HIGHLIGHT_QUERY,
            "",
            "",
        ),
        SyntaxLanguage::C => configuration(
            tree_sitter_c::LANGUAGE.into(),
            "c",
            tree_sitter_c::HIGHLIGHT_QUERY,
            "",
            "",
        ),
        SyntaxLanguage::CSharp => configuration(
            tree_sitter_c_sharp::LANGUAGE.into(),
            "c_sharp",
            tree_sitter_c_sharp::HIGHLIGHTS_QUERY,
            "",
            "",
        ),
        SyntaxLanguage::Cpp => configuration(
            tree_sitter_cpp::LANGUAGE.into(),
            "cpp",
            &[
                tree_sitter_c::HIGHLIGHT_QUERY,
                tree_sitter_cpp::HIGHLIGHT_QUERY,
            ]
            .join("\n"),
            "",
            "",
        ),
        SyntaxLanguage::Css => configuration(
            tree_sitter_css::LANGUAGE.into(),
            "css",
            tree_sitter_css::HIGHLIGHTS_QUERY,
            "",
            "",
        ),
        SyntaxLanguage::Html => configuration(
            tree_sitter_html::LANGUAGE.into(),
            "html",
            tree_sitter_html::HIGHLIGHTS_QUERY,
            tree_sitter_html::INJECTIONS_QUERY,
            "",
        ),
        SyntaxLanguage::JavaScript => configuration(
            tree_sitter_javascript::LANGUAGE.into(),
            "javascript",
            &javascript_highlights(),
            tree_sitter_javascript::INJECTIONS_QUERY,
            tree_sitter_javascript::LOCALS_QUERY,
        ),
        SyntaxLanguage::Json => configuration(
            tree_sitter_json::LANGUAGE.into(),
            "json",
            tree_sitter_json::HIGHLIGHTS_QUERY,
            "",
            "",
        ),
        SyntaxLanguage::Markdown => configuration(
            tree_sitter_md::LANGUAGE.into(),
            "markdown",
            &[
                tree_sitter_md::HIGHLIGHT_QUERY_BLOCK,
                MARKDOWN_BLOCK_HIGHLIGHT_OVERRIDES_QUERY,
            ]
            .join("\n"),
            MARKDOWN_BLOCK_INJECTIONS_QUERY,
            "",
        ),
        SyntaxLanguage::Python => configuration(
            tree_sitter_python::LANGUAGE.into(),
            "python",
            tree_sitter_python::HIGHLIGHTS_QUERY,
            "",
            "",
        ),
        SyntaxLanguage::Rust => configuration(
            tree_sitter_rust::LANGUAGE.into(),
            "rust",
            tree_sitter_rust::HIGHLIGHTS_QUERY,
            tree_sitter_rust::INJECTIONS_QUERY,
            "",
        ),
        SyntaxLanguage::Sql => configuration(
            tree_sitter_sqlite3::LANGUAGE.into(),
            "sql",
            tree_sitter_sqlite3::HIGHLIGHTS_QUERY,
            "",
            "",
        ),
        SyntaxLanguage::Swift => configuration(
            tree_sitter_swift::LANGUAGE.into(),
            "swift",
            tree_sitter_swift::HIGHLIGHTS_QUERY,
            tree_sitter_swift::INJECTIONS_QUERY,
            tree_sitter_swift::LOCALS_QUERY,
        ),
        SyntaxLanguage::Toml => configuration(
            tree_sitter_toml_ng::LANGUAGE.into(),
            "toml",
            tree_sitter_toml_ng::HIGHLIGHTS_QUERY,
            "",
            "",
        ),
        SyntaxLanguage::Tsx => configuration(
            tree_sitter_typescript::LANGUAGE_TSX.into(),
            "tsx",
            &[
                &javascript_highlights(),
                tree_sitter_typescript::HIGHLIGHTS_QUERY,
            ]
            .join("\n"),
            tree_sitter_javascript::INJECTIONS_QUERY,
            &typescript_locals(),
        ),
        SyntaxLanguage::TypeScript => configuration(
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            "typescript",
            &[
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_typescript::HIGHLIGHTS_QUERY,
            ]
            .join("\n"),
            tree_sitter_javascript::INJECTIONS_QUERY,
            &typescript_locals(),
        ),
        SyntaxLanguage::Yaml => configuration(
            tree_sitter_yaml::LANGUAGE.into(),
            "yaml",
            tree_sitter_yaml::HIGHLIGHTS_QUERY,
            "",
            "",
        ),
    }
}

/// Later patterns override the upstream captures on the same nodes. `@none` is
/// not a recognized capture, so it removes a highlight.
///
/// Whole fenced code blocks lose the literal class, which injected code would
/// otherwise inherit wherever its own grammar assigns no class; fences without
/// an injected language read as plain text.
///
/// ATX headings take the title class from the heading node rather than its
/// `inline` child. Tree-sitter-highlight starts injected captures before an
/// outer capture at the same byte, so an outer capture sharing the inline
/// layer's first byte would close in the wrong order.
const MARKDOWN_BLOCK_HIGHLIGHT_OVERRIDES_QUERY: &str = "
(fenced_code_block) @none
(info_string) @text.literal

(atx_heading (inline) @none)
(atx_heading) @text.title
";

/// The upstream Markdown block injections with children included. The block
/// grammar lexes punctuation inside fenced code, HTML blocks, and inline text
/// as child tokens, which an injection would otherwise cut out of the embedded
/// source. Container prefixes such as `> ` come along; the embedded grammars
/// recover from them.
const MARKDOWN_BLOCK_INJECTIONS_QUERY: &str = r#"
(fenced_code_block
  (info_string
    (language) @injection.language)
  (code_fence_content) @injection.content
  (#set! injection.include-children))

((html_block) @injection.content
  (#set! injection.language "html")
  (#set! injection.include-children))

(document
  .
  (section
    .
    (thematic_break)
    (_) @injection.content
    (thematic_break))
  (#set! injection.language "yaml"))

((minus_metadata) @injection.content
  (#set! injection.language "yaml"))

((plus_metadata) @injection.content
  (#set! injection.language "toml"))

((inline) @injection.content
  (#set! injection.language "markdown_inline")
  (#set! injection.include-children))
"#;

fn markdown_inline_configuration() -> Result<HighlightConfiguration, HighlightError> {
    configuration(
        tree_sitter_md::INLINE_LANGUAGE.into(),
        "markdown_inline",
        tree_sitter_md::HIGHLIGHT_QUERY_INLINE,
        tree_sitter_md::INJECTION_QUERY_INLINE,
        "",
    )
}

fn configuration(
    language: Language,
    grammar: &'static str,
    highlights_query: &str,
    injections_query: &str,
    locals_query: &str,
) -> Result<HighlightConfiguration, HighlightError> {
    let mut configuration = HighlightConfiguration::new(
        language,
        grammar,
        highlights_query,
        injections_query,
        locals_query,
    )
    .map_err(|error| HighlightError::InvalidQuery {
        grammar,
        message: error.to_string(),
    })?;
    configuration.configure(&HIGHLIGHT_CLASSES.map(|(name, _)| name));
    Ok(configuration)
}

/// Capture names mapped to token classes; the longest dotted match wins.
///
/// A `None` class still claims its node, so a generic capture such as
/// `@variable` can override an earlier pattern without emitting a token.
const HIGHLIGHT_CLASSES: [(&str, Option<SyntaxTokenClass>); 34] = [
    ("attribute", Some(SyntaxTokenClass::Variable)),
    ("boolean", Some(SyntaxTokenClass::Constant)),
    ("character", Some(SyntaxTokenClass::String)),
    ("comment", Some(SyntaxTokenClass::Comment)),
    ("constant", Some(SyntaxTokenClass::Constant)),
    ("constructor", Some(SyntaxTokenClass::Type)),
    ("escape", Some(SyntaxTokenClass::Constant)),
    ("float", Some(SyntaxTokenClass::Number)),
    ("function", Some(SyntaxTokenClass::Function)),
    ("keyword", Some(SyntaxTokenClass::Keyword)),
    ("markup.bold", Some(SyntaxTokenClass::Keyword)),
    ("markup.heading", Some(SyntaxTokenClass::Tag)),
    ("markup.italic", Some(SyntaxTokenClass::Keyword)),
    ("markup.raw", Some(SyntaxTokenClass::String)),
    ("module", Some(SyntaxTokenClass::Type)),
    ("namespace", Some(SyntaxTokenClass::Type)),
    ("number", Some(SyntaxTokenClass::Number)),
    ("operator", Some(SyntaxTokenClass::Operator)),
    ("property", Some(SyntaxTokenClass::Variable)),
    ("punctuation", None),
    ("string", Some(SyntaxTokenClass::String)),
    ("string.special.key", Some(SyntaxTokenClass::Variable)),
    ("tag", Some(SyntaxTokenClass::Tag)),
    ("text.emphasis", Some(SyntaxTokenClass::Keyword)),
    ("text.literal", Some(SyntaxTokenClass::String)),
    ("text.reference", Some(SyntaxTokenClass::Variable)),
    ("text.strong", Some(SyntaxTokenClass::Keyword)),
    ("text.title", Some(SyntaxTokenClass::Tag)),
    ("text.uri", Some(SyntaxTokenClass::String)),
    ("type", Some(SyntaxTokenClass::Type)),
    ("variable", None),
    ("variable.builtin", Some(SyntaxTokenClass::Keyword)),
    ("variable.member", Some(SyntaxTokenClass::Variable)),
    ("variable.parameter", Some(SyntaxTokenClass::Variable)),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn class_at(source: &str, tokens: &[SyntaxToken], needle: &str) -> Option<SyntaxTokenClass> {
        let start = source.find(needle).unwrap();
        tokens
            .iter()
            .find(|token| token.byte_range().contains(&start))
            .map(SyntaxToken::class)
    }

    #[test]
    fn every_language_produces_tokens() {
        for (language, source) in [
            (SyntaxLanguage::Bash, "if true; then echo \"hi\"; fi"),
            (SyntaxLanguage::C, "int value = 1;"),
            (SyntaxLanguage::CSharp, "var value = 1;"),
            (SyntaxLanguage::Cpp, "auto value = 1;"),
            (SyntaxLanguage::Css, "a { color: red; }"),
            (SyntaxLanguage::Html, "<main data-value=\"1\">text</main>"),
            (SyntaxLanguage::JavaScript, "const value = 1;"),
            (SyntaxLanguage::Json, "{\"key\": 1}"),
            (SyntaxLanguage::Markdown, "# heading with **weight**"),
            (SyntaxLanguage::Python, "value = 1  # note"),
            (SyntaxLanguage::Rust, "let value = 1;"),
            (SyntaxLanguage::Sql, "SELECT id FROM projects;"),
            (SyntaxLanguage::Swift, "let value = 1"),
            (SyntaxLanguage::Toml, "key = 1"),
            (SyntaxLanguage::Tsx, "const view = <main>{value}</main>;"),
            (SyntaxLanguage::TypeScript, "const value: number = 1;"),
            (SyntaxLanguage::Yaml, "key: 1"),
        ] {
            let tokens = highlight(language, source).unwrap();
            assert!(!tokens.is_empty(), "no tokens for {language:?}");
        }
    }

    #[test]
    fn derived_grammars_keep_their_base_highlights() {
        let typescript = "const value: number = 1;";
        let tokens = highlight(SyntaxLanguage::TypeScript, typescript).unwrap();
        assert_eq!(
            class_at(typescript, &tokens, "const"),
            Some(SyntaxTokenClass::Keyword)
        );
        assert_eq!(
            class_at(typescript, &tokens, "number"),
            Some(SyntaxTokenClass::Type)
        );

        let cpp = "int main() { return 0; }";
        let tokens = highlight(SyntaxLanguage::Cpp, cpp).unwrap();
        assert_eq!(
            class_at(cpp, &tokens, "return"),
            Some(SyntaxTokenClass::Keyword)
        );
    }

    #[test]
    fn plain_identifiers_receive_no_token() {
        let source = "let value = 1;";
        let tokens = highlight(SyntaxLanguage::Rust, source).unwrap();

        assert_eq!(
            class_at(source, &tokens, "let"),
            Some(SyntaxTokenClass::Keyword)
        );
        assert_eq!(class_at(source, &tokens, "value"), None);
    }

    #[test]
    fn tokens_are_ordered_disjoint_and_on_character_boundaries() {
        let source = "/* olá\n   ação */\nlet café = \"α\";\n";
        let tokens = highlight(SyntaxLanguage::Rust, source).unwrap();

        assert!(
            tokens
                .windows(2)
                .all(|pair| pair[0].byte_end() <= pair[1].byte_start())
        );
        for token in &tokens {
            assert!(token.byte_start() < token.byte_end());
            assert!(source.is_char_boundary(token.byte_start()));
            assert!(source.is_char_boundary(token.byte_end()));
        }
        assert_eq!(
            class_at(source, &tokens, "ação"),
            Some(SyntaxTokenClass::Comment)
        );
        assert_eq!(
            class_at(source, &tokens, "\"α\""),
            Some(SyntaxTokenClass::String)
        );
    }

    #[test]
    fn markdown_fences_take_only_the_embedded_language_classes() {
        for markdown in [
            "```rust\nfn main() {\n    let total = 1;\n}\n```\n",
            "- item\n\n  ```rust\n  fn main() {\n      let total = 1;\n  }\n  ```\n",
            "> ```rust\n> fn main() {\n>     let total = 1;\n> }\n> ```\n",
        ] {
            let tokens = highlight(SyntaxLanguage::Markdown, markdown).unwrap();
            assert_eq!(
                class_at(markdown, &tokens, "main"),
                Some(SyntaxTokenClass::Function),
                "{markdown}"
            );
            assert_eq!(
                class_at(markdown, &tokens, "let"),
                Some(SyntaxTokenClass::Keyword),
                "{markdown}"
            );
            assert_eq!(class_at(markdown, &tokens, "total"), None, "{markdown}");
        }
    }

    #[test]
    fn markdown_highlights_inline_markup_headings_and_html_blocks() {
        let markdown = "# *Intro* title\n\nSee [docs](https://x.dev) and `code`.\n\n<div>\n<b>bold</b>\n</div>\n";
        let tokens = highlight(SyntaxLanguage::Markdown, markdown).unwrap();

        for (needle, class) in [
            ("Intro", SyntaxTokenClass::Keyword),
            ("title", SyntaxTokenClass::Tag),
            ("docs", SyntaxTokenClass::Variable),
            ("https://x.dev", SyntaxTokenClass::String),
            ("code", SyntaxTokenClass::String),
            ("b>", SyntaxTokenClass::Tag),
        ] {
            assert_eq!(class_at(markdown, &tokens, needle), Some(class), "{needle}");
        }
    }

    #[test]
    fn markdown_fences_without_an_injected_language_stay_plain() {
        let markdown = "```mermaid\ngraph A --> B\n```\n";
        let tokens = highlight(SyntaxLanguage::Markdown, markdown).unwrap();

        assert_eq!(
            class_at(markdown, &tokens, "mermaid"),
            Some(SyntaxTokenClass::String)
        );
        assert_eq!(class_at(markdown, &tokens, "graph"), None);
    }

    #[test]
    fn supported_injections_highlight_embedded_languages() {
        let html = "<script>const value = 1;</script>\n<style>a { color: red; }</style>\n";
        let tokens = highlight(SyntaxLanguage::Html, html).unwrap();
        assert_eq!(
            class_at(html, &tokens, "const"),
            Some(SyntaxTokenClass::Keyword)
        );
        assert_eq!(
            class_at(html, &tokens, "color"),
            Some(SyntaxTokenClass::Variable)
        );
    }

    #[test]
    fn malformed_source_keeps_recognized_captures() {
        let source = "let broken = ;\nasync fn valid() {}\n";
        let tokens = highlight(SyntaxLanguage::Rust, source).unwrap();

        assert_eq!(
            class_at(source, &tokens, "let"),
            Some(SyntaxTokenClass::Keyword)
        );
        assert_eq!(
            class_at(source, &tokens, "async"),
            Some(SyntaxTokenClass::Keyword)
        );
    }

    #[test]
    fn empty_source_has_no_tokens() {
        assert_eq!(highlight(SyntaxLanguage::Rust, ""), Ok(Vec::new()));
    }
}
