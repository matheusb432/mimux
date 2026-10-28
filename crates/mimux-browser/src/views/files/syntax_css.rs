//! The stylesheet classes that color syntax tokens.

use mimux_models::file_preview::syntax_tokens::SyntaxTokenClass;

pub(crate) const fn syntax_css_class(class: SyntaxTokenClass) -> &'static str {
    match class {
        SyntaxTokenClass::Keyword => "syntax-keyword",
        SyntaxTokenClass::String => "syntax-string",
        SyntaxTokenClass::Comment => "syntax-comment",
        SyntaxTokenClass::Type => "syntax-type",
        SyntaxTokenClass::Function => "syntax-function",
        SyntaxTokenClass::Number => "syntax-number",
        SyntaxTokenClass::Constant => "syntax-constant",
        SyntaxTokenClass::Operator => "syntax-operator",
        SyntaxTokenClass::Tag => "syntax-tag",
        SyntaxTokenClass::Variable => "syntax-variable",
    }
}
