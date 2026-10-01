use std::path::Path;

/// A grammar compiled into the highlighter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyntaxLanguage {
    Bash,
    C,
    CSharp,
    Cpp,
    Css,
    Html,
    JavaScript,
    Json,
    Markdown,
    Python,
    Rust,
    Sql,
    Swift,
    Toml,
    Tsx,
    TypeScript,
    Yaml,
}

impl SyntaxLanguage {
    /// Every compiled grammar, in declaration order.
    pub const ALL: [Self; 17] = [
        Self::Bash,
        Self::C,
        Self::CSharp,
        Self::Cpp,
        Self::Css,
        Self::Html,
        Self::JavaScript,
        Self::Json,
        Self::Markdown,
        Self::Python,
        Self::Rust,
        Self::Sql,
        Self::Swift,
        Self::Toml,
        Self::Tsx,
        Self::TypeScript,
        Self::Yaml,
    ];

    /// Resolves a grammar from a well-known file name or a case-insensitive
    /// extension without consulting the file system.
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let file_name = path.file_name()?.to_str()?;
        Self::from_file_name(file_name).or_else(|| {
            let extension = path.extension()?.to_str()?;
            Self::from_extension(&extension.to_ascii_lowercase())
        })
    }

    fn from_file_name(file_name: &str) -> Option<Self> {
        match file_name {
            ".bash_aliases" | ".bash_profile" | ".bashrc" | ".profile" | ".zprofile"
            | ".zshenv" | ".zshrc" => Some(Self::Bash),
            "Cargo.lock" | "uv.lock" => Some(Self::Toml),
            _ => None,
        }
    }

    fn from_extension(extension: &str) -> Option<Self> {
        match extension {
            "bash" | "sh" | "zsh" => Some(Self::Bash),
            "c" | "h" => Some(Self::C),
            "cs" => Some(Self::CSharp),
            "c++" | "cc" | "cpp" | "cxx" | "h++" | "hh" | "hpp" | "hxx" => Some(Self::Cpp),
            "css" => Some(Self::Css),
            "htm" | "html" => Some(Self::Html),
            "cjs" | "js" | "jsx" | "mjs" => Some(Self::JavaScript),
            "json" | "jsonc" => Some(Self::Json),
            "markdown" | "md" => Some(Self::Markdown),
            "py" | "pyi" | "pyw" => Some(Self::Python),
            "rs" => Some(Self::Rust),
            "sql" => Some(Self::Sql),
            "swift" => Some(Self::Swift),
            "toml" => Some(Self::Toml),
            "tsx" => Some(Self::Tsx),
            "cts" | "mts" | "ts" => Some(Self::TypeScript),
            "yaml" | "yml" => Some(Self::Yaml),
            _ => None,
        }
    }

    /// Resolves the language named by an injection query, such as a Markdown
    /// fence info string or an HTML `<script>` element.
    pub(crate) fn from_injection_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "bash" | "sh" | "shell" | "zsh" => Some(Self::Bash),
            "c" => Some(Self::C),
            "c#" | "c_sharp" | "cs" | "csharp" => Some(Self::CSharp),
            "c++" | "cpp" => Some(Self::Cpp),
            "css" => Some(Self::Css),
            "html" => Some(Self::Html),
            "javascript" | "js" | "jsx" => Some(Self::JavaScript),
            "json" | "jsonc" => Some(Self::Json),
            "markdown" | "md" => Some(Self::Markdown),
            "py" | "python" => Some(Self::Python),
            "rs" | "rust" => Some(Self::Rust),
            "sql" | "sqlite" => Some(Self::Sql),
            "swift" => Some(Self::Swift),
            "toml" => Some(Self::Toml),
            "tsx" => Some(Self::Tsx),
            "ts" | "typescript" => Some(Self::TypeScript),
            "yaml" | "yml" => Some(Self::Yaml),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_resolve_case_insensitively() {
        for (path, expected) in [
            ("a.SH", SyntaxLanguage::Bash),
            ("a.H", SyntaxLanguage::C),
            ("a.Cs", SyntaxLanguage::CSharp),
            ("a.HPP", SyntaxLanguage::Cpp),
            ("a.CSS", SyntaxLanguage::Css),
            ("a.Htm", SyntaxLanguage::Html),
            ("a.MJS", SyntaxLanguage::JavaScript),
            ("a.Json", SyntaxLanguage::Json),
            ("a.MD", SyntaxLanguage::Markdown),
            ("a.PYI", SyntaxLanguage::Python),
            ("a.Rs", SyntaxLanguage::Rust),
            ("a.SQL", SyntaxLanguage::Sql),
            ("a.SwIfT", SyntaxLanguage::Swift),
            ("a.ToMl", SyntaxLanguage::Toml),
            ("a.TSX", SyntaxLanguage::Tsx),
            ("a.Mts", SyntaxLanguage::TypeScript),
            ("a.YmL", SyntaxLanguage::Yaml),
        ] {
            assert_eq!(
                SyntaxLanguage::from_path(Path::new(path)),
                Some(expected),
                "{path}"
            );
        }
    }

    #[test]
    fn well_known_file_names_resolve_without_an_extension() {
        assert_eq!(
            SyntaxLanguage::from_path(Path::new("/home/u/.zshrc")),
            Some(SyntaxLanguage::Bash)
        );
        assert_eq!(
            SyntaxLanguage::from_path(Path::new("/repo/Cargo.lock")),
            Some(SyntaxLanguage::Toml)
        );
    }

    #[test]
    fn unknown_or_missing_extensions_resolve_none() {
        for path in ["file.zzzunknown", "Makefile", "cargo.LOCK", ""] {
            assert_eq!(SyntaxLanguage::from_path(Path::new(path)), None, "{path}");
        }
    }
}
