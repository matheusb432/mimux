//! Architecture gate for the `check-structure` verb.
//!
//! Workspace dependency edges must follow the path-derived crate roles. The gate reads every
//! direct normal, build, development, and unknown edge from Cargo metadata. Semantic judgments
//! such as handler shape, presentation policy, and module layout remain review concerns.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    path::Path,
};

use anyhow::{Context as _, Result};
use cargo_metadata::{CargoOpt, DependencyKind, Metadata, MetadataCommand, Package, TargetKind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CrateRole {
    Models,
    Wire,
    Application,
    Infra,
    Server,
    Transport,
    Client,
    SharedTopLevel,
    Backend,
    Frontend,
    Automation,
    TestHarness,
}

struct WorkspaceCrate<'metadata> {
    package: &'metadata Package,
    directory: String,
    role: Option<CrateRole>,
}

pub fn exec(root: &Path) -> Result<()> {
    let violations = collect_violations(root)?;
    for violation in &violations {
        eprintln!("check-structure violation: {violation}");
    }
    if !violations.is_empty() {
        eprintln!(
            "\n{} architecture violation(s) -- workspace dependencies must follow AGENTS.md",
            violations.len()
        );
        std::process::exit(3);
    }

    println!("OK: architecture gate passed");
    Ok(())
}

pub(super) fn top_level_library_packages(root: &Path) -> Result<Vec<String>> {
    let metadata = load_metadata(root)?;
    let members = workspace_crates(&metadata)?;
    let mut packages = members
        .iter()
        .filter(|member| is_top_level_shared(member.role) && has_library_target(member.package))
        .map(|member| member.package.name.to_string())
        .collect::<Vec<_>>();
    packages.sort();
    Ok(packages)
}

fn collect_violations(root: &Path) -> Result<Vec<Violation>> {
    let metadata = load_metadata(root)?;
    let members = workspace_crates(&metadata)?;
    let mut violations = placement_violations(&members);
    violations.extend(dependency_violations(&metadata, &members));
    violations.sort();
    Ok(violations)
}

fn load_metadata(root: &Path) -> Result<Metadata> {
    MetadataCommand::new()
        .manifest_path(root.join("Cargo.toml"))
        .features(CargoOpt::AllFeatures)
        .exec()
        .with_context(|| {
            format!(
                "check-structure: reading the crate graph under {}",
                root.display()
            )
        })
}

fn workspace_crates(metadata: &Metadata) -> Result<Vec<WorkspaceCrate<'_>>> {
    let workspace_root = metadata
        .workspace_root
        .as_std_path()
        .canonicalize()
        .context("canonicalizing the workspace root")?;
    metadata
        .workspace_packages()
        .into_iter()
        .map(|package| {
            let manifest_directory = package
                .manifest_path
                .parent()
                .context("workspace package manifest has no parent directory")?
                .as_std_path()
                .canonicalize()
                .with_context(|| {
                    format!("canonicalizing the manifest directory for {}", package.name)
                })?;
            let relative = manifest_directory
                .strip_prefix(&workspace_root)
                .with_context(|| {
                    format!(
                        "workspace package {} is outside {}",
                        package.name,
                        workspace_root.display()
                    )
                })?
                .to_string_lossy()
                .into_owned();
            Ok(WorkspaceCrate {
                package,
                role: classify(&relative),
                directory: relative,
            })
        })
        .collect()
}

fn classify(directory: &str) -> Option<CrateRole> {
    match directory {
        "crates/models" => Some(CrateRole::Models),
        "crates/wire" => Some(CrateRole::Wire),
        "crates/backend/application" => Some(CrateRole::Application),
        "crates/backend/infra" => Some(CrateRole::Infra),
        "crates/backend/server" => Some(CrateRole::Server),
        "crates/frontend/transport" => Some(CrateRole::Transport),
        "crates/frontend/client" => Some(CrateRole::Client),
        "xtask" => Some(CrateRole::Automation),
        _ if direct_child(directory, "crates")
            && directory != "crates/backend"
            && directory != "crates/frontend" =>
        {
            Some(CrateRole::SharedTopLevel)
        }
        _ if direct_child(directory, "crates/backend") => Some(CrateRole::Backend),
        _ if direct_child(directory, "crates/frontend") => Some(CrateRole::Frontend),
        _ if directory.starts_with("tests/") => Some(CrateRole::TestHarness),
        _ => None,
    }
}

fn direct_child(directory: &str, parent: &str) -> bool {
    directory
        .strip_prefix(parent)
        .and_then(|suffix| suffix.strip_prefix('/'))
        .is_some_and(|name| !name.is_empty() && !name.contains('/'))
}

fn placement_violations(members: &[WorkspaceCrate<'_>]) -> Vec<Violation> {
    let mut violations = Vec::new();
    for member in members {
        let Some(role) = member.role else {
            violations.push(Violation::new(
                &member.directory,
                "<classified crate directory>",
                "package",
                "workspace packages must occupy a classified crate directory",
            ));
            continue;
        };
        if is_top_level_shared(Some(role)) && !has_library_target(member.package) {
            violations.push(Violation::new(
                &member.directory,
                "<library target>",
                "package",
                "top-level shared crates must provide a library target",
            ));
        }
    }
    violations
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

fn is_top_level_shared(role: Option<CrateRole>) -> bool {
    matches!(
        role,
        Some(CrateRole::Models | CrateRole::Wire | CrateRole::SharedTopLevel)
    )
}

fn dependency_violations(metadata: &Metadata, members: &[WorkspaceCrate<'_>]) -> Vec<Violation> {
    let member_by_id = members
        .iter()
        .map(|member| (&member.package.id, member))
        .collect::<HashMap<_, _>>();
    let workspace_ids = member_by_id.keys().copied().collect::<HashSet<_>>();
    let Some(resolve) = &metadata.resolve else {
        return Vec::new();
    };

    let mut violations = Vec::new();
    for node in &resolve.nodes {
        if !workspace_ids.contains(&node.id) {
            continue;
        }
        let source = member_by_id[&node.id];
        let Some(source_role) = source.role else {
            continue;
        };
        for dependency in &node.deps {
            let Some(target) = member_by_id.get(&dependency.pkg) else {
                continue;
            };
            let Some(target_role) = target.role else {
                continue;
            };
            let kinds = if dependency.dep_kinds.is_empty() {
                vec![DependencyKind::Normal]
            } else {
                dependency.dep_kinds.iter().map(|kind| kind.kind).collect()
            };
            for kind in kinds {
                if !allows(source_role, target_role) {
                    violations.push(Violation::new(
                        &source.directory,
                        &target.directory,
                        dependency_kind(kind),
                        rule(source_role),
                    ));
                }
            }
        }
    }
    violations
}

fn allows(source: CrateRole, target: CrateRole) -> bool {
    match source {
        CrateRole::Models => false,
        CrateRole::Wire => target == CrateRole::Models,
        CrateRole::Application => matches!(target, CrateRole::Models | CrateRole::Wire),
        CrateRole::Infra => matches!(target, CrateRole::Application | CrateRole::Models),
        CrateRole::Server => matches!(
            target,
            CrateRole::Application
                | CrateRole::Infra
                | CrateRole::Models
                | CrateRole::Wire
                | CrateRole::Backend
        ),
        CrateRole::Transport => target == CrateRole::Wire,
        CrateRole::Client => matches!(
            target,
            CrateRole::Models | CrateRole::Wire | CrateRole::Transport | CrateRole::Frontend
        ),
        CrateRole::SharedTopLevel => {
            matches!(
                target,
                CrateRole::Models | CrateRole::Wire | CrateRole::SharedTopLevel
            )
        }
        CrateRole::Backend => matches!(
            target,
            CrateRole::Application
                | CrateRole::Infra
                | CrateRole::Models
                | CrateRole::Wire
                | CrateRole::Backend
        ),
        CrateRole::Frontend => matches!(
            target,
            CrateRole::Models | CrateRole::Wire | CrateRole::Transport | CrateRole::Frontend
        ),
        CrateRole::Automation => {
            matches!(target, CrateRole::Automation | CrateRole::TestHarness)
        }
        CrateRole::TestHarness => true,
    }
}

fn dependency_kind(kind: DependencyKind) -> &'static str {
    match kind {
        DependencyKind::Normal => "normal",
        DependencyKind::Development => "development",
        DependencyKind::Build => "build",
        _ => "unknown",
    }
}

fn rule(role: CrateRole) -> &'static str {
    match role {
        CrateRole::Models => "models may not depend on workspace crates",
        CrateRole::Wire => "wire may depend only on models",
        CrateRole::Application => "application may depend only on models or wire",
        CrateRole::Infra => "infra may depend only on application or models",
        CrateRole::Server => {
            "server may depend only on application, infra, models, wire, or backend crates"
        }
        CrateRole::Transport => "transport may depend only on wire",
        CrateRole::Client => {
            "client may depend only on models, wire, transport, or frontend crates"
        }
        CrateRole::SharedTopLevel => {
            "shared top-level crates may depend only on models, wire, or shared top-level crates"
        }
        CrateRole::Backend => {
            "backend crates may depend only on application, infra, models, wire, or backend crates"
        }
        CrateRole::Frontend => {
            "frontend crates may depend only on models, wire, transport, or frontend crates"
        }
        CrateRole::Automation => "automation may not depend on product crates",
        CrateRole::TestHarness => "test harnesses may depend on any workspace crate",
    }
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Violation {
    source: String,
    target: String,
    kind: String,
    rule: String,
}

impl Violation {
    fn new(
        source: impl Into<String>,
        target: impl Into<String>,
        kind: impl Into<String>,
        rule: impl Into<String>,
    ) -> Self {
        Self {
            source: source.into(),
            target: target.into(),
            kind: kind.into(),
            rule: rule.into(),
        }
    }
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

#[cfg(test)]
mod tests {
    use std::{fmt::Write as _, path::Path};

    use super::*;

    struct Member<'a> {
        directory: &'a str,
        package: &'a str,
        dependencies: &'a str,
    }

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    fn workspace(members: &[Member<'_>]) -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        let list = members
            .iter()
            .map(|member| format!("\"{}\"", member.directory))
            .collect::<Vec<_>>()
            .join(", ");
        write(
            temp.path(),
            "Cargo.toml",
            &format!("[workspace]\nresolver = \"3\"\nmembers = [{list}]\n"),
        );
        for member in members {
            seed_member(temp.path(), member);
        }
        temp
    }

    fn seed_member(root: &Path, member: &Member<'_>) {
        let mut manifest = format!(
            "[package]\nname = \"{}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
            member.package
        );
        write!(manifest, "{}", member.dependencies).unwrap();
        write(root, &format!("{}/Cargo.toml", member.directory), &manifest);
        write(root, &format!("{}/src/lib.rs", member.directory), "");
    }

    #[test]
    fn allows_an_inward_workspace_graph() {
        let temp = workspace(&[
            Member {
                directory: "crates/models",
                package: "models",
                dependencies: "",
            },
            Member {
                directory: "crates/wire",
                package: "wire",
                dependencies: "\n[dependencies]\nmodels = { path = \"../models\" }\n",
            },
            Member {
                directory: "crates/backend/application",
                package: "application",
                dependencies: "\n[dependencies]\nmodels = { path = \"../../models\" }\nwire = { path = \"../../wire\" }\n",
            },
            Member {
                directory: "crates/backend/infra",
                package: "infra",
                dependencies: "\n[dependencies]\napplication = { path = \"../application\" }\nmodels = { path = \"../../models\" }\n",
            },
            Member {
                directory: "crates/backend/server",
                package: "server",
                dependencies: "\n[dependencies]\napplication = { path = \"../application\" }\ninfra = { path = \"../infra\" }\nmodels = { path = \"../../models\" }\nwire = { path = \"../../wire\" }\n",
            },
            Member {
                directory: "crates/frontend/transport",
                package: "transport",
                dependencies: "\n[dependencies]\nwire = { path = \"../../wire\" }\n",
            },
            Member {
                directory: "crates/frontend/client",
                package: "client",
                dependencies: "\n[dependencies]\nmodels = { path = \"../../models\" }\nwire = { path = \"../../wire\" }\ntransport = { path = \"../transport\" }\n",
            },
            Member {
                directory: "crates/shared",
                package: "shared",
                dependencies: "\n[dependencies]\nmodels = { path = \"../models\" }\nwire = { path = \"../wire\" }\n",
            },
            Member {
                directory: "crates/backend/worker",
                package: "worker",
                dependencies: "\n[dependencies]\napplication = { path = \"../application\" }\ninfra = { path = \"../infra\" }\nmodels = { path = \"../../models\" }\nwire = { path = \"../../wire\" }\n",
            },
            Member {
                directory: "crates/frontend/view",
                package: "view",
                dependencies: "\n[dependencies]\nmodels = { path = \"../../models\" }\nwire = { path = \"../../wire\" }\ntransport = { path = \"../transport\" }\n",
            },
            Member {
                directory: "xtask",
                package: "fixture_xtask",
                dependencies: "",
            },
            Member {
                directory: "tests/e2e",
                package: "fixture_e2e",
                dependencies: "\n[dependencies]\nserver = { path = \"../../crates/backend/server\" }\nclient = { path = \"../../crates/frontend/client\" }\n",
            },
        ]);

        assert_eq!(collect_violations(temp.path()).unwrap(), Vec::new());
    }

    #[test]
    fn rejects_backend_frontend_crossings_for_every_dependency_kind() {
        let temp = workspace(&[
            Member {
                directory: "crates/backend/source",
                package: "backend_source",
                dependencies: "\n[dependencies]\nfrontend_normal = { path = \"../../frontend/normal\" }\n\n[build-dependencies]\nfrontend_build = { path = \"../../frontend/build\" }\n\n[dev-dependencies]\nfrontend_dev = { path = \"../../frontend/dev\" }\n",
            },
            Member {
                directory: "crates/frontend/source",
                package: "frontend_source",
                dependencies: "\n[dependencies]\nbackend_normal = { path = \"../../backend/normal\" }\n\n[build-dependencies]\nbackend_build = { path = \"../../backend/build\" }\n\n[dev-dependencies]\nbackend_dev = { path = \"../../backend/dev\" }\n",
            },
            Member {
                directory: "crates/frontend/normal",
                package: "frontend_normal",
                dependencies: "",
            },
            Member {
                directory: "crates/frontend/build",
                package: "frontend_build",
                dependencies: "",
            },
            Member {
                directory: "crates/frontend/dev",
                package: "frontend_dev",
                dependencies: "",
            },
            Member {
                directory: "crates/backend/normal",
                package: "backend_normal",
                dependencies: "",
            },
            Member {
                directory: "crates/backend/build",
                package: "backend_build",
                dependencies: "",
            },
            Member {
                directory: "crates/backend/dev",
                package: "backend_dev",
                dependencies: "",
            },
        ]);

        let violations = collect_violations(temp.path()).unwrap();
        let rendered = violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");

        assert_eq!(violations.len(), 6, "{rendered}");
        for (source, target, kind) in [
            ("crates/backend/source", "crates/frontend/normal", "normal"),
            ("crates/backend/source", "crates/frontend/build", "build"),
            (
                "crates/backend/source",
                "crates/frontend/dev",
                "development",
            ),
            ("crates/frontend/source", "crates/backend/normal", "normal"),
            ("crates/frontend/source", "crates/backend/build", "build"),
            (
                "crates/frontend/source",
                "crates/backend/dev",
                "development",
            ),
        ] {
            assert!(
                violations.iter().any(|violation| {
                    violation.source == source
                        && violation.target == target
                        && violation.kind == kind
                }),
                "missing {source} -> {target} ({kind}) in {rendered}"
            );
        }
    }

    #[test]
    fn rejects_a_shared_top_level_dependency_on_a_backend_crate() {
        let temp = workspace(&[
            Member {
                directory: "crates/shared",
                package: "shared",
                dependencies: "\n[dependencies]\nworker = { path = \"../backend/worker\" }\n",
            },
            Member {
                directory: "crates/backend/worker",
                package: "worker",
                dependencies: "",
            },
        ]);

        let violations = collect_violations(temp.path()).unwrap();

        assert_eq!(
            violations,
            [Violation::new(
                "crates/shared",
                "crates/backend/worker",
                "normal",
                "shared top-level crates may depend only on models, wire, or shared top-level crates",
            )]
        );
    }

    #[test]
    fn rejects_a_top_level_package_without_a_library_target() {
        let temp = workspace(&[Member {
            directory: "crates/tool",
            package: "tool",
            dependencies: "",
        }]);
        std::fs::remove_file(temp.path().join("crates/tool/src/lib.rs")).unwrap();
        write(temp.path(), "crates/tool/src/main.rs", "fn main() {}\n");

        let violations = collect_violations(temp.path()).unwrap();

        assert_eq!(
            violations,
            [Violation::new(
                "crates/tool",
                "<library target>",
                "package",
                "top-level shared crates must provide a library target",
            )]
        );
    }
}
