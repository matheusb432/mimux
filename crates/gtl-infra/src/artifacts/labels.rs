use gtl_models::{
    diffs::{CommitIdAbbreviation, DiffViewTitle, ExtensionFilterMode, ReviewCommentSide},
    settings::ViewerLanguage,
};

/// Copy owned by the offline document, independent of the viewer catalog.
pub(super) struct Labels {
    pub files: &'static str,
    pub commits: &'static str,
    pub no_commits: &'static str,
    pub repositories: &'static str,
    pub empty: &'static str,
    pub expand_line: &'static str,
    pub hidden_files: &'static str,
    pub old_line: &'static str,
    pub new_line: &'static str,
    pub line: &'static str,
    pub source: &'static str,
    pub old_side: &'static str,
    pub new_side: &'static str,
    pub outdated: &'static str,
    pub outdated_reason: &'static str,
    language: ViewerLanguage,
}

impl Labels {
    pub const fn new(language: ViewerLanguage) -> Self {
        match language {
            ViewerLanguage::EnUs => Self {
                files: "Changed files",
                commits: "Commits",
                no_commits: "No commits",
                repositories: "Repositories",
                empty: "No changes",
                expand_line: "Show complete line",
                hidden_files: "Files hidden by the saved extension filter",
                old_line: "Old line",
                new_line: "New line",
                line: "Line",
                source: "Source",
                old_side: "old",
                new_side: "new",
                outdated: "outdated",
                outdated_reason: "written on another version of this file",
                language,
            },
            ViewerLanguage::PtBr => Self {
                files: "Arquivos alterados",
                commits: "Commits",
                no_commits: "Nenhum commit",
                repositories: "Repositórios",
                empty: "Nenhuma alteração",
                expand_line: "Mostrar linha completa",
                hidden_files: "Arquivos ocultos pelo filtro de extensões salvo",
                old_line: "Linha anterior",
                new_line: "Linha nova",
                line: "Linha",
                source: "Código",
                old_side: "anterior",
                new_side: "novo",
                outdated: "desatualizado",
                outdated_reason: "escrito em outra versão deste arquivo",
                language,
            },
        }
    }

    pub fn title(title: &DiffViewTitle) -> String {
        match title {
            DiffViewTitle::Diff => "diff".into(),
            DiffViewTitle::MergeDiff => "merge-diff".into(),
            DiffViewTitle::Commit { id } => format!(
                "commit {}",
                id.abbreviated(CommitIdAbbreviation::TenCharacters)
            ),
            DiffViewTitle::Named { name } => name.to_string(),
        }
    }

    pub fn commit_count(&self, count: usize) -> String {
        match (self.language, count) {
            (ViewerLanguage::PtBr, 0) => "nenhum commit".into(),
            (_, 1) => "1 commit".into(),
            (_, _) => format!("{count} commits"),
        }
    }

    pub fn outdated_comment_count(&self, count: usize) -> String {
        match (self.language, count) {
            (ViewerLanguage::EnUs, 1) => "1 outdated comment".into(),
            (ViewerLanguage::EnUs, _) => format!("{count} outdated comments"),
            (ViewerLanguage::PtBr, 1) => "1 comentário desatualizado".into(),
            (ViewerLanguage::PtBr, _) => format!("{count} comentários desatualizados"),
        }
    }

    pub const fn side(&self, side: ReviewCommentSide) -> &'static str {
        match side {
            ReviewCommentSide::Old => self.old_side,
            ReviewCommentSide::New => self.new_side,
        }
    }

    pub const fn filter_mode(&self, mode: ExtensionFilterMode) -> &'static str {
        match (self.language, mode) {
            (ViewerLanguage::EnUs, ExtensionFilterMode::Hide) => "hide",
            (ViewerLanguage::EnUs, ExtensionFilterMode::Only) => "show only",
            (ViewerLanguage::PtBr, ExtensionFilterMode::Hide) => "ocultar",
            (ViewerLanguage::PtBr, ExtensionFilterMode::Only) => "mostrar apenas",
        }
    }
}
