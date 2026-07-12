use std::{
    collections::BTreeSet,
    ffi::OsStr,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use syn::{
    ItemUse, Path as SynPath, UseTree,
    visit::{self, Visit},
};

const TARGET_CRATES: &[&str] = &["crates/domain/src", "crates/application/src"];
const MAX_SOURCE_DEPTH: usize = 2;
const FORBIDDEN_DEPENDENCIES: &[(&str, &[&str])] = &[
    ("std::fs", &["std", "fs"]),
    ("std::process", &["std", "process"]),
    ("std::env", &["std", "env"]),
    ("tokio", &["tokio"]),
    ("axum", &["axum"]),
];
/// Multiplexer/shell names that must not leak into `domain`/`application` —
/// that knowledge belongs behind the `ShellClient` port in `infra`.
const FORBIDDEN_TERMS: &[&str] = &["zellij", "zsh"];

/// `crates/transport` is sans-I/O by design: pure state machines fed bytes and
/// an injected millisecond clock. These symbols would smuggle in real sockets,
/// tasks, threads, or wall-clock reads, so they're banned outright.
const TRANSPORT_CRATE_SRC: &str = "crates/transport/src";
const TRANSPORT_BANNED_SYMBOLS: &[&str] = &[
    "tokio",
    "axum",
    "web_sys",
    "web-sys",
    "std::net",
    "std::thread",
    "Instant::now",
    "SystemTime::now",
];

fn transport_banned_symbols() -> &'static [&'static str] {
    TRANSPORT_BANNED_SYMBOLS
}

/// Case-sensitive scan for [`TRANSPORT_BANNED_SYMBOLS`], reporting each hit as
/// `path:line`. Textual like [`forbidden_term_hits`], not AST-aware: comments
/// and doc comments count too, since these symbols have no business appearing
/// in the sans-I/O crate at all.
fn transport_banned_symbol_hits(content: &str, path: &Path) -> Vec<String> {
    content
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            transport_banned_symbols()
                .iter()
                .any(|sym| line.contains(sym))
        })
        .map(|(idx, _)| format!("{}:{}", path.display(), idx + 1))
        .collect()
}

fn collect_transport_violations(root: &Path) -> Result<Vec<Violation>> {
    let src_dir = root.join(TRANSPORT_CRATE_SRC);
    if !src_dir.exists() {
        return Ok(Vec::new());
    }

    let mut files = Vec::new();
    collect_rs_files(&src_dir, &mut files)
        .with_context(|| format!("scanning {TRANSPORT_CRATE_SRC}"))?;
    files.sort();

    let mut violations = Vec::new();
    for file in files {
        let repo_relative = file
            .strip_prefix(root)
            .expect("scanned file must live under the repo root")
            .to_path_buf();
        let source = std::fs::read_to_string(&file)
            .with_context(|| format!("reading {}", file.display()))?;
        for hit in transport_banned_symbol_hits(&source, &repo_relative) {
            violations.push(Violation::ForbiddenIoSymbol { hit });
        }
    }
    Ok(violations)
}

pub fn exec(root: &Path) -> Result<()> {
    let violations = collect_violations(root)?;
    if violations.is_empty() {
        println!(
            "OK: structure checks passed for crates/domain/src, crates/application/src, and crates/transport/src"
        );
        return Ok(());
    }
    bail!(render_violations(&violations));
}

fn collect_violations(root: &Path) -> Result<Vec<Violation>> {
    let mut violations = Vec::new();
    for crate_src in TARGET_CRATES {
        violations.extend(collect_crate_violations(root, crate_src)?);
    }
    violations.extend(collect_transport_violations(root)?);
    violations.sort_by(|left, right| {
        left.path()
            .cmp(right.path())
            .then_with(|| left.kind_label().cmp(right.kind_label()))
    });
    Ok(violations)
}

fn collect_crate_violations(root: &Path, crate_src: &'static str) -> Result<Vec<Violation>> {
    let src_dir = root.join(crate_src);
    let mut files = Vec::new();
    collect_rs_files(&src_dir, &mut files).with_context(|| format!("scanning {crate_src}"))?;
    files.sort();

    let mut violations = Vec::new();
    for file in files {
        let repo_relative = file
            .strip_prefix(root)
            .expect("scanned file must live under the repo root")
            .to_path_buf();
        let depth = file
            .strip_prefix(&src_dir)
            .expect("scanned file must live under its crate src root")
            .components()
            .count();
        if depth > MAX_SOURCE_DEPTH {
            violations.push(Violation::DepthCap {
                crate_src,
                file: repo_relative.clone(),
                depth,
            });
        }

        let source = std::fs::read_to_string(&file)
            .with_context(|| format!("reading {}", file.display()))?;
        for dependency in forbidden_dependencies(&source)
            .with_context(|| format!("parsing {}", repo_relative.display()))?
        {
            violations.push(Violation::ForbiddenDependency {
                crate_src,
                file: repo_relative.clone(),
                dependency,
            });
        }
        for hit in forbidden_term_hits(&source, &repo_relative) {
            violations.push(Violation::ForbiddenTerm { crate_src, hit });
        }
    }

    Ok(violations)
}

fn collect_rs_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_rs_files(&path, files)?;
        } else if path.extension() == Some(OsStr::new("rs")) {
            files.push(path);
        }
    }
    Ok(())
}

/// Case-insensitive line scan for [`FORBIDDEN_TERMS`], reporting each hit as
/// `path:line`. Unlike [`forbidden_dependencies`] this is deliberately
/// textual, not AST-aware — comments, identifiers, and string literals all
/// count, since the point is that these names have no business appearing in
/// `domain`/`application` at all.
fn forbidden_term_hits(content: &str, path: &Path) -> Vec<String> {
    content
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let lower = line.to_lowercase();
            FORBIDDEN_TERMS.iter().any(|term| lower.contains(term))
        })
        .map(|(idx, _)| format!("{}:{}", path.display(), idx + 1))
        .collect()
}

fn forbidden_dependencies(source: &str) -> Result<BTreeSet<&'static str>> {
    let file = syn::parse_file(source)?;
    let mut visitor = ForbiddenDependencyVisitor::default();
    visitor.visit_file(&file);
    Ok(visitor.hits)
}

fn render_violations(violations: &[Violation]) -> String {
    let mut lines = vec!["structure check failed:".to_string()];
    for violation in violations {
        lines.push(format!("- {}", violation.message()));
    }
    lines.join("\n")
}

fn forbidden_from_path(path: &SynPath) -> Option<&'static str> {
    let names = path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>();
    forbidden_from_names(names.iter().map(String::as_str))
}

fn forbidden_from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<&'static str> {
    let names = names.into_iter().collect::<Vec<_>>();
    FORBIDDEN_DEPENDENCIES
        .iter()
        .find_map(|(dependency, prefix)| {
            names.as_slice().starts_with(prefix).then_some(*dependency)
        })
}

fn collect_use_tree(tree: &UseTree, prefix: &mut Vec<String>, hits: &mut BTreeSet<&'static str>) {
    match tree {
        UseTree::Path(use_path) => {
            prefix.push(use_path.ident.to_string());
            collect_use_tree(&use_path.tree, prefix, hits);
            prefix.pop();
        }
        UseTree::Name(use_name) => {
            prefix.push(use_name.ident.to_string());
            record_forbidden_use(prefix, hits);
            prefix.pop();
        }
        UseTree::Rename(use_rename) => {
            prefix.push(use_rename.ident.to_string());
            record_forbidden_use(prefix, hits);
            prefix.pop();
        }
        UseTree::Glob(_) => record_forbidden_use(prefix, hits),
        UseTree::Group(use_group) => {
            for item in &use_group.items {
                collect_use_tree(item, prefix, hits);
            }
        }
    }
}

fn record_forbidden_use(prefix: &[String], hits: &mut BTreeSet<&'static str>) {
    if let Some(dependency) = forbidden_from_names(prefix.iter().map(String::as_str)) {
        hits.insert(dependency);
    }
}

#[derive(Default)]
struct ForbiddenDependencyVisitor {
    hits: BTreeSet<&'static str>,
}

impl<'ast> Visit<'ast> for ForbiddenDependencyVisitor {
    fn visit_item_use(&mut self, node: &'ast ItemUse) {
        collect_use_tree(&node.tree, &mut Vec::new(), &mut self.hits);
        visit::visit_item_use(self, node);
    }

    fn visit_path(&mut self, node: &'ast SynPath) {
        if let Some(dependency) = forbidden_from_path(node) {
            self.hits.insert(dependency);
        }
        visit::visit_path(self, node);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Violation {
    ForbiddenDependency {
        crate_src: &'static str,
        file: PathBuf,
        dependency: &'static str,
    },
    DepthCap {
        crate_src: &'static str,
        file: PathBuf,
        depth: usize,
    },
    ForbiddenTerm {
        crate_src: &'static str,
        /// `path:line` of the hit, as produced by `forbidden_term_hits`.
        hit: String,
    },
    ForbiddenIoSymbol {
        /// `path:line` of the hit, as produced by `transport_banned_symbol_hits`.
        hit: String,
    },
}

impl Violation {
    fn path(&self) -> &Path {
        match self {
            Self::ForbiddenDependency { file, .. } | Self::DepthCap { file, .. } => file.as_path(),
            Self::ForbiddenTerm { hit, .. } | Self::ForbiddenIoSymbol { hit } => {
                Path::new(hit.as_str())
            }
        }
    }

    fn kind_label(&self) -> &str {
        match self {
            Self::ForbiddenDependency { dependency, .. } => dependency,
            Self::DepthCap { .. } => "depth-cap",
            Self::ForbiddenTerm { .. } => "forbidden-term",
            Self::ForbiddenIoSymbol { .. } => "forbidden-io-symbol",
        }
    }

    fn message(&self) -> String {
        match self {
            Self::ForbiddenDependency {
                crate_src,
                file,
                dependency,
            } => format!(
                "{} uses forbidden dependency `{dependency}` under `{crate_src}`",
                file.display()
            ),
            Self::DepthCap {
                crate_src,
                file,
                depth,
            } => format!(
                "{} exceeds the max source depth ({depth} > {MAX_SOURCE_DEPTH}) under `{crate_src}`",
                file.display()
            ),
            Self::ForbiddenTerm { crate_src, hit } => {
                format!("{hit} mentions a forbidden multiplexer/shell name under `{crate_src}`")
            }
            Self::ForbiddenIoSymbol { hit } => {
                format!("{hit} mentions a forbidden I/O symbol under `{TRANSPORT_CRATE_SRC}`")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_a_valid_shallow_layout() {
        let root = tempfile::tempdir().unwrap();
        write_repo_file(
            root.path(),
            "crates/domain/src/lib.rs",
            "pub mod tracking;\n",
        );
        write_repo_file(
            root.path(),
            "crates/domain/src/tracking/mod.rs",
            "pub fn id() {}\n",
        );
        write_repo_file(
            root.path(),
            "crates/application/src/lib.rs",
            "pub mod sessions;\n",
        );
        write_repo_file(
            root.path(),
            "crates/application/src/sessions/list.rs",
            "pub fn list() {}\n",
        );

        let violations = collect_violations(root.path()).unwrap();

        assert!(
            violations.is_empty(),
            "expected no violations, got {violations:?}"
        );
    }

    #[test]
    fn rejects_a_forbidden_usage() {
        let root = tempfile::tempdir().unwrap();
        write_repo_file(
            root.path(),
            "crates/domain/src/lib.rs",
            "pub mod tracking;\n",
        );
        write_repo_file(
            root.path(),
            "crates/domain/src/tracking/mod.rs",
            "pub fn env_var() { let _ = std::env::var(\"HOME\"); }\n",
        );
        write_repo_file(
            root.path(),
            "crates/application/src/lib.rs",
            "pub fn ok() {}\n",
        );

        let err = exec(root.path()).unwrap_err().to_string();

        assert!(err.contains("std::env"));
        assert!(err.contains("crates/domain/src/tracking/mod.rs"));
    }

    #[test]
    fn ignores_forbidden_names_in_comments_and_doc_comments() {
        let root = tempfile::tempdir().unwrap();
        write_repo_file(
            root.path(),
            "crates/domain/src/lib.rs",
            "pub mod tracking;\n",
        );
        write_repo_file(
            root.path(),
            "crates/domain/src/tracking/mod.rs",
            "//! mention tokio here without using it\n/// axum::Router stays in docs only\npub fn ok() {}\n",
        );
        write_repo_file(
            root.path(),
            "crates/application/src/lib.rs",
            "pub fn ok() {}\n",
        );

        let violations = collect_violations(root.path()).unwrap();

        assert!(
            violations.is_empty(),
            "expected no violations, got {violations:?}"
        );
    }

    #[test]
    fn rejects_a_nested_source_file_beyond_the_depth_cap() {
        let root = tempfile::tempdir().unwrap();
        write_repo_file(
            root.path(),
            "crates/domain/src/lib.rs",
            "pub mod tracking;\n",
        );
        write_repo_file(
            root.path(),
            "crates/domain/src/tracking/history/event.rs",
            "pub fn event() {}\n",
        );
        write_repo_file(
            root.path(),
            "crates/application/src/lib.rs",
            "pub fn ok() {}\n",
        );

        let err = exec(root.path()).unwrap_err().to_string();

        assert!(err.contains("max source depth"));
        assert!(err.contains("crates/domain/src/tracking/history/event.rs"));
    }

    fn write_repo_file(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    #[test]
    fn forbidden_terms_flag_core_crate_sources() {
        let hits = forbidden_term_hits("zellij is nice", Path::new("crates/application/src/x.rs"));
        assert!(!hits.is_empty());
        assert!(
            forbidden_term_hits("attach args", Path::new("crates/application/src/x.rs")).is_empty()
        );
    }

    #[test]
    fn transport_crate_forbids_io_symbols() {
        let banned = transport_banned_symbols();
        for sym in [
            "tokio",
            "axum",
            "web_sys",
            "std::net",
            "std::thread",
            "Instant::now",
            "SystemTime::now",
        ] {
            assert!(
                banned.contains(&sym),
                "expected transport ban to include {sym}"
            );
        }
    }

    #[test]
    fn rejects_a_forbidden_multiplexer_or_shell_name() {
        let root = tempfile::tempdir().unwrap();
        write_repo_file(
            root.path(),
            "crates/domain/src/lib.rs",
            "pub mod tracking;\n",
        );
        write_repo_file(
            root.path(),
            "crates/domain/src/tracking/mod.rs",
            "//! zellij session bookkeeping\npub fn ok() {}\n",
        );
        write_repo_file(
            root.path(),
            "crates/application/src/lib.rs",
            "pub fn ok() {}\n",
        );

        let err = exec(root.path()).unwrap_err().to_string();

        assert!(err.contains("crates/domain/src/tracking/mod.rs:1"));
    }

    #[test]
    fn rejects_an_io_symbol_leaking_into_transport() {
        let root = tempfile::tempdir().unwrap();
        write_repo_file(root.path(), "crates/domain/src/lib.rs", "pub fn ok() {}\n");
        write_repo_file(
            root.path(),
            "crates/application/src/lib.rs",
            "pub fn ok() {}\n",
        );
        write_repo_file(
            root.path(),
            "crates/transport/src/lib.rs",
            "pub fn spawn_it() { tokio::spawn(async {}); }\n",
        );

        let err = exec(root.path()).unwrap_err().to_string();

        assert!(err.contains("crates/transport/src/lib.rs:1"));
        assert!(err.contains("forbidden I/O symbol"));
    }

    #[test]
    fn accepts_a_transport_crate_with_no_io_symbols() {
        let root = tempfile::tempdir().unwrap();
        write_repo_file(root.path(), "crates/domain/src/lib.rs", "pub fn ok() {}\n");
        write_repo_file(
            root.path(),
            "crates/application/src/lib.rs",
            "pub fn ok() {}\n",
        );
        write_repo_file(
            root.path(),
            "crates/transport/src/lib.rs",
            "pub type Millis = u64;\n",
        );

        let violations = collect_violations(root.path()).unwrap();

        assert!(
            violations.is_empty(),
            "expected no violations, got {violations:?}"
        );
    }
}
