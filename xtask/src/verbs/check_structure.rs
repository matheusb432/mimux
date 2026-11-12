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
            "\n{} architecture violation(s) -- workspace packages must follow the architecture policy",
            violations.len()
        );
        std::process::exit(3);
    }

    println!("OK: architecture gate passed");
    Ok(())
}

pub(super) fn shared_library_packages(root: &Path) -> Result<Vec<String>> {
    let metadata = load_metadata(root)?;
    let mut packages = workspace_crates(&metadata)?
        .into_values()
        .filter(|workspace_crate| {
            matches!(workspace_crate.role, Role::Models | Role::Wire)
                && has_library_target(workspace_crate.package)
        })
        .map(|workspace_crate| workspace_crate.package.name.to_string())
        .collect::<Vec<_>>();
    packages.sort();
    Ok(packages)
}

fn collect_violations(root: &Path) -> Result<Vec<Violation>> {
    let metadata = load_metadata(root)?;
    let workspace_crates = workspace_crates(&metadata)?;
    let mut violations = workspace_crates
        .values()
        .filter(|workspace_crate| workspace_crate.role == Role::Unclassified)
        .map(|workspace_crate| Violation::Unclassified {
            package: workspace_crate.package.name.to_string(),
            directory: workspace_crate.directory.clone(),
        })
        .collect::<Vec<_>>();
    let Some(resolve) = &metadata.resolve else {
        return Ok(violations);
    };

    for node in &resolve.nodes {
        collect_node_violations(node, &workspace_crates, &mut violations);
    }
    violations.sort();
    Ok(violations)
}

fn collect_node_violations(
    node: &cargo_metadata::Node,
    workspace_crates: &HashMap<PackageId, WorkspaceCrate<'_>>,
    violations: &mut Vec<Violation>,
) {
    let Some(source) = workspace_crates.get(&node.id) else {
        return;
    };
    for dependency in &node.deps {
        collect_dependency_violations(source, dependency, workspace_crates, violations);
    }
}

fn collect_dependency_violations(
    source: &WorkspaceCrate<'_>,
    dependency: &cargo_metadata::NodeDep,
    workspace_crates: &HashMap<PackageId, WorkspaceCrate<'_>>,
    violations: &mut Vec<Violation>,
) {
    let Some(target) = workspace_crates.get(&dependency.pkg) else {
        return;
    };
    for kind in dependency_kinds(dependency) {
        if let Some(rule) = forbidden_rule(source.role, target.role) {
            violations.push(Violation::Dependency {
                source: source.directory.clone(),
                target: target.directory.clone(),
                kind,
                rule,
            });
        }
    }
}

fn load_metadata(root: &Path) -> Result<Metadata> {
    MetadataCommand::new()
        .manifest_path(root.join("Cargo.toml"))
        .features(CargoOpt::AllFeatures)
        .other_options(vec!["--locked".to_owned()])
        .exec()
        .with_context(|| format!("reading the crate graph under {}", root.display()))
}

fn workspace_crates(metadata: &Metadata) -> Result<HashMap<PackageId, WorkspaceCrate<'_>>> {
    metadata
        .workspace_packages()
        .into_iter()
        .map(|package| {
            let manifest_directory = package
                .manifest_path
                .parent()
                .with_context(|| format!("finding the manifest directory for {}", package.name))?;
            let directory = manifest_directory
                .strip_prefix(&metadata.workspace_root)
                .with_context(|| {
                    format!(
                        "classifying {} relative to {}",
                        package.manifest_path, metadata.workspace_root
                    )
                })?
                .as_str()
                .replace(std::path::MAIN_SEPARATOR, "/");
            let role = classify(package.name.as_ref()).unwrap_or(Role::Unclassified);
            Ok((
                package.id.clone(),
                WorkspaceCrate {
                    package,
                    directory,
                    role,
                },
            ))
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
    BackendLibrary,
    Wire,
    Application,
    Infra,
    NativeService,
    Migrator,
    Server,
    Cli,
    Distribution,
    Transport,
    Frontend,
    RpcClient,
    /// The Model Context Protocol server the installed CLI runs for coding agents.
    Mcp,
    Client,
    NativeClient,
    TerminalEngine,
    Renderer,
    Automation,
    TestHarness,
    Unclassified,
}

const PACKAGE_ROLES: &[(&str, Role)] = &[
    ("mimux", Role::Distribution),
    ("mimux-application", Role::Application),
    ("mimux-ast-parser", Role::BackendLibrary),
    ("mimux-benchmarks", Role::TestHarness),
    ("mimux-browser-benchmarks", Role::TestHarness),
    ("mimux-browser", Role::Client),
    ("mimux-cli", Role::Cli),
    ("mimux-client", Role::RpcClient),
    ("mimux-gui", Role::NativeClient),
    ("mimux-gui-tests", Role::TestHarness),
    ("mimux-i18n", Role::Frontend),
    ("mimux-infra", Role::Infra),
    ("mimux-mcp", Role::Mcp),
    ("mimux-native-service", Role::NativeService),
    ("mimux-migrator", Role::Migrator),
    ("mimux-models", Role::Models),
    ("mimux-pet", Role::NativeClient),
    ("mimux-server", Role::Server),
    ("mimux-terminal-engine", Role::TerminalEngine),
    ("mimux-terminal-oracle", Role::TestHarness),
    ("mimux-terminal-renderer", Role::Renderer),
    ("mimux-transport", Role::Transport),
    ("mimux-ui-contracts", Role::Frontend),
    ("mimux-wire", Role::Wire),
    ("xtask", Role::Automation),
];

fn classify(package_name: &str) -> Option<Role> {
    PACKAGE_ROLES
        .iter()
        .find_map(|&(candidate, role)| (candidate == package_name).then_some(role))
}

fn forbidden_rule(source: Role, target: Role) -> Option<&'static str> {
    if matches!(source, Role::Unclassified) || matches!(target, Role::Unclassified) {
        return None;
    }
    if allowed(source, target) {
        return None;
    }
    Some(match (source, target) {
        (
            Role::Server,
            Role::Frontend | Role::RpcClient | Role::Mcp | Role::Client | Role::Transport,
        ) => "server may not depend on frontend crates",
        (
            Role::Frontend | Role::RpcClient | Role::Mcp | Role::Client | Role::Transport,
            Role::Server | Role::Application | Role::Infra | Role::BackendLibrary,
        ) => "frontend crates may not depend on backend crates",
        (Role::Models | Role::NativeService, _) => {
            "models and native-service adapters may not depend on workspace crates"
        }
        (Role::BackendLibrary, _) => "backend libraries may not depend on workspace crates",
        (Role::Wire, _) => "wire may depend only on models",
        (Role::Application, _) => {
            "application may depend only on models, wire, or backend libraries"
        }
        (Role::Infra, _) => {
            "infra may depend only on application, models, backend libraries, migration, or native-service adapters"
        }
        (Role::Migrator, _) => "migration library may not depend on workspace crates",
        (Role::Server, _) => {
            "server may depend only on models, wire, application, infra, or backend libraries"
        }
        (Role::Cli, _) => {
            "installed CLI may depend only on native service, models, wire, the reusable gRPC client, and the MCP server"
        }
        (Role::Distribution, _) => "distribution may depend only on installed process-root crates",
        (Role::Transport, _) => "transport may depend only on wire",
        (Role::Mcp, _) => {
            "the MCP server may depend only on models, wire, and the reusable gRPC client"
        }
        (Role::Frontend | Role::RpcClient, _) => {
            "frontend crates may not depend on the client process root"
        }
        (Role::Client, _) => {
            "client may depend only on models, wire, transport, or frontend libraries"
        }
        (Role::NativeClient, _) => {
            "native client may depend only on models, wire, application, transport, the reusable gRPC client, the terminal engine, the terminal renderer, or native-service adapters"
        }
        (Role::TerminalEngine, _) => "the terminal engine may depend only on models",
        (Role::Renderer, _) => "terminal renderer may depend only on models",
        (Role::Automation, _) => {
            "automation may not depend on product or test crates, which every recipe would recompile"
        }
        (Role::TestHarness | Role::Unclassified, _) => return None,
    })
}

fn allowed(source: Role, target: Role) -> bool {
    match source {
        Role::Models
        | Role::BackendLibrary
        | Role::NativeService
        | Role::Migrator
        | Role::Unclassified => false,
        Role::Wire | Role::TerminalEngine | Role::Renderer => target == Role::Models,
        Role::Application => matches!(target, Role::Models | Role::Wire | Role::BackendLibrary),
        Role::Infra => matches!(
            target,
            Role::Models
                | Role::Application
                | Role::BackendLibrary
                | Role::NativeService
                | Role::Migrator
        ),
        Role::Server => matches!(
            target,
            Role::Models | Role::Wire | Role::Application | Role::Infra | Role::BackendLibrary
        ),
        Role::Distribution => matches!(target, Role::Cli | Role::Server),
        Role::Transport => target == Role::Wire,
        Role::Frontend | Role::RpcClient => matches!(
            target,
            Role::Models | Role::Wire | Role::Transport | Role::Frontend | Role::RpcClient
        ),
        Role::Client => matches!(
            target,
            Role::Models | Role::Wire | Role::Transport | Role::Frontend | Role::RpcClient
        ),
        Role::Cli => matches!(
            target,
            Role::NativeService | Role::RpcClient | Role::Mcp | Role::Models | Role::Wire
        ),
        Role::Mcp => matches!(target, Role::Models | Role::Wire | Role::RpcClient),
        Role::NativeClient => matches!(
            target,
            Role::Models
                | Role::Wire
                | Role::Application
                | Role::Transport
                | Role::RpcClient
                | Role::TerminalEngine
                | Role::Renderer
                | Role::NativeService
        ),
        Role::Automation => target == Role::Automation,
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
enum Violation {
    Dependency {
        source: String,
        target: String,
        kind: &'static str,
        rule: &'static str,
    },
    Unclassified {
        package: String,
        directory: String,
    },
}

impl fmt::Display for Violation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dependency {
                source,
                target,
                kind,
                rule,
            } => write!(
                formatter,
                "[crate graph] {source} -> {target} ({kind}) -- {rule}"
            ),
            Self::Unclassified { package, directory } => write!(
                formatter,
                "[workspace] {package} at {directory} -- workspace packages must have an architecture role"
            ),
        }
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

#[cfg(test)]
mod tests {
    use super::{Role, classify, forbidden_rule};

    #[test]
    fn benchmark_package_is_a_test_harness() {
        assert!(matches!(
            classify("mimux-benchmarks"),
            Some(Role::TestHarness)
        ));
    }

    #[test]
    fn migrator_package_is_a_migration_library() {
        assert!(matches!(classify("mimux-migrator"), Some(Role::Migrator)));
    }

    #[test]
    fn installed_cli_is_an_independent_process_root() {
        assert!(matches!(classify("mimux-cli"), Some(Role::Cli)));
    }

    #[test]
    fn native_service_is_a_shared_adapter() {
        assert!(matches!(
            classify("mimux-native-service"),
            Some(Role::NativeService)
        ));
    }

    #[test]
    fn installed_cli_uses_the_grpc_client_without_application_adapters_or_ui_libraries() {
        let rpc_client = classify("mimux-client").unwrap();
        let ui_library = classify("mimux-ui-contracts").unwrap();
        assert!(forbidden_rule(Role::Cli, rpc_client).is_none());
        for target in [Role::Application, Role::Infra, ui_library] {
            assert!(forbidden_rule(Role::Cli, target).is_some());
        }
    }

    #[test]
    fn mcp_server_is_a_frontend_the_installed_cli_runs() {
        let mcp = classify("mimux-mcp").unwrap();
        assert!(forbidden_rule(Role::Cli, mcp).is_none());
        for target in [Role::Models, Role::Wire, Role::RpcClient] {
            assert!(forbidden_rule(mcp, target).is_none());
        }
        for target in [
            Role::Application,
            Role::Infra,
            Role::Server,
            Role::Cli,
            Role::NativeService,
        ] {
            assert!(forbidden_rule(mcp, target).is_some());
        }
        assert!(forbidden_rule(Role::Server, mcp).is_some());
    }

    #[test]
    fn native_client_composes_application_and_rpc_client_without_backend_adapters() {
        let native_client = classify("mimux-gui").unwrap();
        for target in [
            Role::Application,
            Role::RpcClient,
            Role::Transport,
            Role::TerminalEngine,
            Role::NativeService,
        ] {
            assert!(forbidden_rule(native_client, target).is_none());
        }
        for target in [Role::Infra, Role::Server, Role::Cli] {
            assert!(forbidden_rule(native_client, target).is_some());
        }
    }

    #[test]
    fn terminal_renderer_serves_the_native_client_and_depends_only_on_models() {
        let renderer = classify("mimux-terminal-renderer").unwrap();
        assert!(forbidden_rule(Role::NativeClient, renderer).is_none());
        assert!(forbidden_rule(renderer, Role::Models).is_none());
        for target in [Role::Wire, Role::Application, Role::Infra, Role::RpcClient] {
            assert!(forbidden_rule(renderer, target).is_some());
        }
        for source in [Role::Server, Role::Client, Role::Cli] {
            assert!(forbidden_rule(source, renderer).is_some());
        }
    }

    #[test]
    fn infrastructure_avoids_wire_contracts_process_roots_and_rpc_clients() {
        for target in [Role::Wire, Role::Cli, Role::Server, Role::RpcClient] {
            assert!(forbidden_rule(Role::Infra, target).is_some());
        }
    }

    #[test]
    fn syntax_parser_is_a_backend_library() {
        assert!(matches!(
            classify("mimux-ast-parser"),
            Some(Role::BackendLibrary)
        ));
    }

    #[test]
    fn installable_package_is_a_distribution_root() {
        assert!(matches!(classify("mimux"), Some(Role::Distribution)));
    }

    #[test]
    fn terminal_engine_depends_only_on_models() {
        let engine = classify("mimux-terminal-engine").unwrap();
        assert!(forbidden_rule(engine, Role::Models).is_none());
        for target in [
            Role::Wire,
            Role::Application,
            Role::RpcClient,
            Role::Frontend,
        ] {
            assert!(forbidden_rule(engine, target).is_some());
        }
    }

    #[test]
    fn automation_may_not_depend_on_product_or_test_crates() {
        for target in [Role::Infra, Role::Server, Role::TestHarness] {
            assert!(forbidden_rule(Role::Automation, target).is_some());
        }
    }
}
