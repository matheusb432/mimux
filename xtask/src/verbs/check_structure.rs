use std::{collections::HashMap, fmt, path::Path};

use anyhow::{Context as _, Result};
use cargo_metadata::{
    CargoOpt, DependencyKind, Metadata, MetadataCommand, Package, PackageId, TargetKind,
};

pub fn exec(root: &Path) -> Result<()> {
    let violations = collect_violations(root)?;
    for violation in &violations {
        eprintln!("check-structure violation: {violation}");
    }
    if !violations.is_empty() {
        eprintln!(
            "\n{} architecture violation(s) -- workspace dependencies must follow the architecture policy",
            violations.len()
        );
        std::process::exit(3);
    }

    println!("OK: architecture gate passed");
    Ok(())
}

pub(super) fn top_level_library_packages(root: &Path) -> Result<Vec<String>> {
    let metadata = load_metadata(root)?;
    let mut packages = workspace_crates(&metadata)
        .into_values()
        .filter(|workspace_crate| {
            matches!(
                workspace_crate.role,
                Role::Models | Role::Wire | Role::Shared
            ) && has_library_target(workspace_crate.package)
        })
        .map(|workspace_crate| workspace_crate.package.name.to_string())
        .collect::<Vec<_>>();
    packages.sort();
    Ok(packages)
}

fn collect_violations(root: &Path) -> Result<Vec<Violation>> {
    let metadata = load_metadata(root)?;
    let workspace_crates = workspace_crates(&metadata);
    let Some(resolve) = &metadata.resolve else {
        return Ok(Vec::new());
    };

    let mut violations = Vec::new();
    for node in &resolve.nodes {
        let Some(source) = workspace_crates.get(&node.id) else {
            continue;
        };
        for dependency in &node.deps {
            let Some(target) = workspace_crates.get(&dependency.pkg) else {
                continue;
            };
            for kind in dependency_kinds(dependency) {
                if let Some(rule) = forbidden_rule(source.role, target.role) {
                    violations.push(Violation {
                        source: source.directory.clone(),
                        target: target.directory.clone(),
                        kind,
                        rule,
                    });
                }
            }
        }
    }
    violations.sort();
    Ok(violations)
}

fn load_metadata(root: &Path) -> Result<Metadata> {
    MetadataCommand::new()
        .manifest_path(root.join("Cargo.toml"))
        .features(CargoOpt::AllFeatures)
        .exec()
        .with_context(|| format!("reading the crate graph under {}", root.display()))
}

fn workspace_crates(metadata: &Metadata) -> HashMap<PackageId, WorkspaceCrate<'_>> {
    metadata
        .workspace_packages()
        .into_iter()
        .filter_map(|package| {
            let directory = package
                .manifest_path
                .parent()?
                .strip_prefix(&metadata.workspace_root)
                .ok()?
                .as_str()
                .replace(std::path::MAIN_SEPARATOR, "/");
            Some((package, directory))
        })
        .filter_map(|(package, directory)| {
            classify(&directory).map(|role| (package, directory, role))
        })
        .map(|(package, directory, role)| {
            (
                package.id.clone(),
                WorkspaceCrate {
                    package,
                    directory,
                    role,
                },
            )
        })
        .collect()
}

struct WorkspaceCrate<'metadata> {
    package: &'metadata Package,
    directory: String,
    role: Role,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Role {
    Models,
    Wire,
    Shared,
    Application,
    Infra,
    Backend,
    Server,
    Transport,
    Frontend,
    Client,
    Automation,
    TestHarness,
}

fn classify(directory: &str) -> Option<Role> {
    match directory {
        "crates/mimux-models" => Some(Role::Models),
        "crates/mimux-wire" => Some(Role::Wire),
        "crates/backend/mimux-application" => Some(Role::Application),
        "crates/backend/mimux-infra" => Some(Role::Infra),
        "crates/backend/mimux-server" => Some(Role::Server),
        "crates/frontend/mimux-transport" => Some(Role::Transport),
        "crates/frontend/mimux-client" => Some(Role::Client),
        "xtask" => Some(Role::Automation),
        _ if direct_child(directory, "crates") => Some(Role::Shared),
        _ if direct_child(directory, "crates/backend") => Some(Role::Backend),
        _ if direct_child(directory, "crates/frontend") => Some(Role::Frontend),
        _ if directory.starts_with("tests/") => Some(Role::TestHarness),
        _ => None,
    }
}

fn direct_child(directory: &str, parent: &str) -> bool {
    directory
        .strip_prefix(parent)
        .and_then(|suffix| suffix.strip_prefix('/'))
        .is_some_and(|name| !name.is_empty() && !name.contains('/'))
}

fn forbidden_rule(source: Role, target: Role) -> Option<&'static str> {
    if allowed(source, target) {
        return None;
    }
    Some(match (source, target) {
        (Role::Backend | Role::Server, Role::Frontend | Role::Client | Role::Transport) => {
            "backend crates may not depend on frontend crates"
        }
        (
            Role::Frontend | Role::Client | Role::Transport,
            Role::Backend | Role::Server | Role::Application | Role::Infra,
        ) => "frontend crates may not depend on backend crates",
        (Role::Models, _) => "models may not depend on workspace crates",
        (Role::Wire, _) => "wire may depend only on models",
        (Role::Shared, _) => "top-level crates may depend only on top-level crates",
        (Role::Application, _) => "application may depend only on models or wire",
        (Role::Infra, _) => "infra may depend only on application or models",
        (Role::Backend, _) => "backend crates may not depend on the server process root",
        (Role::Server, _) => "server may depend only on top-level or backend crates",
        (Role::Transport, _) => "transport may depend only on wire",
        (Role::Frontend, _) => "frontend crates may not depend on the client process root",
        (Role::Client, _) => "client may depend only on top-level or frontend crates",
        (Role::Automation, _) => "automation may not depend on product crates",
        (Role::TestHarness, _) => return None,
    })
}

fn allowed(source: Role, target: Role) -> bool {
    match source {
        Role::Models => false,
        Role::Wire => target == Role::Models,
        Role::Shared => matches!(target, Role::Models | Role::Wire | Role::Shared),
        Role::Application => matches!(target, Role::Models | Role::Wire),
        Role::Infra => matches!(target, Role::Models | Role::Application),
        Role::Backend => matches!(
            target,
            Role::Models | Role::Wire | Role::Application | Role::Infra | Role::Backend
        ),
        Role::Server => matches!(
            target,
            Role::Models | Role::Wire | Role::Application | Role::Infra | Role::Backend
        ),
        Role::Transport => target == Role::Wire,
        Role::Frontend => matches!(
            target,
            Role::Models | Role::Wire | Role::Transport | Role::Frontend
        ),
        Role::Client => matches!(
            target,
            Role::Models | Role::Wire | Role::Transport | Role::Frontend
        ),
        Role::Automation => matches!(target, Role::Automation | Role::TestHarness),
        Role::TestHarness => true,
    }
}

fn dependency_kinds(dependency: &cargo_metadata::NodeDep) -> Vec<&'static str> {
    if dependency.dep_kinds.is_empty() {
        vec!["normal"]
    } else {
        dependency
            .dep_kinds
            .iter()
            .map(|dependency| dependency_kind_name(dependency.kind))
            .collect()
    }
}

fn has_library_target(package: &Package) -> bool {
    package.targets.iter().any(|target| {
        target.kind.iter().any(|kind| {
            matches!(
                kind,
                TargetKind::Lib
                    | TargetKind::RLib
                    | TargetKind::DyLib
                    | TargetKind::CDyLib
                    | TargetKind::StaticLib
                    | TargetKind::ProcMacro
            )
        })
    })
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Violation {
    source: String,
    target: String,
    kind: &'static str,
    rule: &'static str,
}

impl fmt::Display for Violation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "[crate graph] {} -> {} ({}) -- {}",
            self.source, self.target, self.kind, self.rule
        )
    }
}

const fn dependency_kind_name(kind: DependencyKind) -> &'static str {
    match kind {
        DependencyKind::Normal => "normal",
        DependencyKind::Development => "development",
        DependencyKind::Build => "build",
        _ => "unknown",
    }
}
