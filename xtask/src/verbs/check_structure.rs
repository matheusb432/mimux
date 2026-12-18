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

    let package_names = metadata
        .packages
        .iter()
        .map(|package| (&package.id, package.name.as_ref()))
        .collect::<HashMap<&PackageId, &str>>();
    for node in &resolve.nodes {
        collect_node_violations(node, &workspace_crates, &package_names, &mut violations);
    }
    violations.sort();
    Ok(violations)
}

fn collect_node_violations(
    node: &cargo_metadata::Node,
    workspace_crates: &HashMap<PackageId, WorkspaceCrate<'_>>,
    package_names: &HashMap<&PackageId, &str>,
    violations: &mut Vec<Violation>,
) {
    let Some(source) = workspace_crates.get(&node.id) else {
        return;
    };
    for dependency in &node.deps {
        if workspace_crates.contains_key(&dependency.pkg) {
            collect_dependency_violations(source, dependency, workspace_crates, violations);
        } else if let Some(name) = package_names.get(&dependency.pkg) {
            collect_external_violations(source, dependency, name, violations);
        }
    }
}

/// Reports a framework or storage crate that `source`'s role keeps out of its normal and build
/// dependencies; tests may still use it.
fn collect_external_violations(
    source: &WorkspaceCrate<'_>,
    dependency: &cargo_metadata::NodeDep,
    name: &str,
    violations: &mut Vec<Violation>,
) {
    let Some(rule) = forbidden_external_rule(source.role, name) else {
        return;
    };
    for kind in dependency_kinds(dependency) {
        if kind != DependencyKind::Development {
            violations.push(Violation::External {
                source: source.directory.clone(),
                target: name.to_owned(),
                kind: dependency_kind_name(kind),
                rule,
            });
        }
    }
}

fn forbidden_external_rule(source: Role, external: &str) -> Option<&'static str> {
    const GRPC_AND_WEB: [&str; 6] = [
        "axum",
        "reqwest",
        "tonic",
        "tonic-health",
        "tonic-prost",
        "tonic-web",
    ];
    let (forbidden, rule): (&[&str], _) = match source {
        Role::Models => (
            &[
                "axum",
                "prost",
                "reqwest",
                "sqlx",
                "tonic",
                "tonic-health",
                "tonic-prost",
                "tonic-web",
            ],
            "models may not depend on web, gRPC, or storage frameworks",
        ),
        Role::Application => (
            &GRPC_AND_WEB,
            "application may not depend on web or gRPC frameworks",
        ),
        Role::SharedAdapter => (
            &[
                "axum",
                "reqwest",
                "sqlx",
                "tonic",
                "tonic-health",
                "tonic-prost",
                "tonic-web",
            ],
            "shared adapters may not depend on web, gRPC, or storage frameworks",
        ),
        Role::Wire => (
            &["axum", "reqwest", "sqlx"],
            "wire may not depend on web or storage frameworks",
        ),
        Role::RpcClient | Role::Frontend | Role::Client | Role::NativeClient | Role::Mcp => {
            (&["sqlx"], "clients reach storage through a server")
        }
        _ => return None,
    };
    forbidden.contains(&external).then_some(rule)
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
    // A crate's tests may enable its own test-only features through a dev-dependency on itself.
    if target.package.id == source.package.id {
        return;
    }
    for kind in dependency_kinds(dependency) {
        if let Some(rule) = forbidden_package_edge(
            (source.package.name.as_ref(), source.module, source.role),
            (target.package.name.as_ref(), target.module, target.role),
            kind,
        ) {
            violations.push(Violation::Dependency {
                source: source.directory.clone(),
                target: target.directory.clone(),
                kind: dependency_kind_name(kind),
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
                    module: module_of(package.name.as_ref()),
                },
            ))
        })
        .collect()
}

struct WorkspaceCrate<'metadata> {
    package: &'metadata Package,
    directory: String,
    role: Role,
    module: Module,
}

/// The module a package belongs to, which its name prefix names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Module {
    Core,
    /// Replication between boxes, which every module replicates its records through.
    Replica,
    Git,
    Tasks,
}

fn module_of(package_name: &str) -> Module {
    if package_name.starts_with("mimux-replica-") {
        Module::Replica
    } else if package_name.starts_with("gtl-") {
        Module::Git
    } else if package_name.starts_with("pwf-") {
        Module::Tasks
    } else {
        Module::Core
    }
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
    /// A module's server library, which only mimux-server hosts.
    ModuleServer,
    /// mimux-server's Unix-socket or named-pipe endpoint and listener, which every module's local
    /// clients reach it through.
    LocalTransport,
    /// Marks that compile away outside benchmark builds, which any crate may place.
    Instrumentation,
    /// An adapter shared across process roots without pulling in the rest of infrastructure.
    SharedAdapter,
    Unclassified,
}

impl Role {
    /// Process roots and clients compose modules, so they alone reach another module's crates.
    const fn may_cross_modules(self) -> bool {
        matches!(
            self,
            Self::Server
                | Self::Distribution
                | Self::Cli
                | Self::Mcp
                | Self::NativeClient
                | Self::Client
                | Self::RpcClient
                | Self::TestHarness
        )
    }
}

const PACKAGE_ROLES: &[(&str, Role)] = &[
    ("gtl-application", Role::Application),
    ("gtl-cli", Role::Cli),
    ("gtl-client", Role::RpcClient),
    ("gtl-infra", Role::Infra),
    ("gtl-models", Role::Models),
    ("gtl-parser", Role::BackendLibrary),
    ("gtl-server", Role::ModuleServer),
    ("gtl-stage-trace", Role::Instrumentation),
    ("gtl-tests", Role::TestHarness),
    ("gtl-tui", Role::Frontend),
    ("gtl-wire", Role::Wire),
    ("mimux", Role::Distribution),
    ("mimux-android", Role::NativeClient),
    ("mimux-application", Role::Application),
    ("mimux-ast-parser", Role::BackendLibrary),
    ("mimux-benchmarks", Role::TestHarness),
    ("mimux-browser-benchmarks", Role::TestHarness),
    ("mimux-browser", Role::Client),
    ("mimux-cli", Role::Cli),
    ("mimux-client", Role::RpcClient),
    ("mimux-codex-locks", Role::SharedAdapter),
    ("mimux-gui", Role::NativeClient),
    ("mimux-gui-tests", Role::TestHarness),
    ("mimux-i18n", Role::Frontend),
    ("mimux-infra", Role::Infra),
    ("mimux-local-transport", Role::LocalTransport),
    ("mimux-mcp", Role::Mcp),
    ("mimux-native-service", Role::NativeService),
    ("mimux-migrator", Role::Migrator),
    ("mimux-models", Role::Models),
    ("mimux-pet", Role::NativeClient),
    ("mimux-replica-application", Role::Application),
    ("mimux-replica-infra", Role::Infra),
    ("mimux-replica-models", Role::Models),
    ("mimux-server", Role::Server),
    ("mimux-terminal-engine", Role::TerminalEngine),
    ("mimux-terminal-oracle", Role::TestHarness),
    ("mimux-terminal-renderer", Role::Renderer),
    ("mimux-test-features", Role::Automation),
    ("mimux-transport", Role::Transport),
    ("mimux-ui-contracts", Role::Frontend),
    ("mimux-wake-on-lan", Role::SharedAdapter),
    ("mimux-wire", Role::Wire),
    ("pwf-app", Role::Distribution),
    ("pwf-application", Role::Application),
    ("pwf-cli", Role::Cli),
    ("pwf-client", Role::RpcClient),
    ("pwf-infra", Role::Infra),
    ("pwf-land", Role::Frontend),
    ("pwf-marker-sections", Role::BackendLibrary),
    ("pwf-mcp", Role::Mcp),
    ("pwf-models", Role::Models),
    ("pwf-nvim", Role::Cli),
    ("pwf-search", Role::BackendLibrary),
    ("pwf-server", Role::ModuleServer),
    ("pwf-tests", Role::TestHarness),
    ("pwf-text-query", Role::BackendLibrary),
    ("pwf-tui", Role::Frontend),
    ("pwf-wire", Role::Wire),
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
        (_, Role::ModuleServer) => "only mimux-server hosts a module's server library",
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
        (Role::BackendLibrary, _) => "backend libraries may depend only on backend libraries",
        (Role::LocalTransport, _) => "local transport may depend only on models",
        (Role::Instrumentation, _) => "instrumentation may not depend on workspace crates",
        (Role::SharedAdapter, _) => "a shared adapter may depend only on models and application",
        (Role::Wire, _) => "wire may depend only on models",
        (Role::Application, _) => {
            "application may depend only on models, wire, or backend libraries"
        }
        (Role::Infra, _) => {
            "infra may depend only on application, models, wire, backend libraries, migration, native-service adapters, or shared adapters"
        }
        (Role::Migrator, _) => "migration library may not depend on workspace crates",
        (Role::Server, _) => {
            "server may depend only on models, wire, application, infra, backend libraries, module servers, local transport, or shared adapters"
        }
        (Role::ModuleServer, _) => {
            "a module's server library may depend only on its models, wire, application, infra, backend libraries, or local transport"
        }
        (Role::Cli, _) => {
            "installed CLI may depend only on native service, models, wire, the reusable gRPC client, frontend libraries, and the MCP server"
        }
        (Role::Distribution, _) => "distribution may depend only on installed process-root crates",
        (Role::Transport, _) => "transport may depend only on wire",
        (Role::Mcp, _) => {
            "the MCP server may depend only on models, wire, frontend libraries, the reusable gRPC client, or shared adapters"
        }
        (Role::Frontend | Role::RpcClient, _) => {
            "frontend crates may not depend on the client process root"
        }
        (Role::Client, _) => {
            "client may depend only on models, wire, transport, or frontend libraries"
        }
        (Role::NativeClient, _) => {
            "native client may depend only on models, wire, application, transport, the reusable gRPC client, the terminal engine, the terminal renderer, native-service adapters, or shared adapters"
        }
        (Role::TerminalEngine, _) => "the terminal engine may depend only on models",
        (Role::Renderer, _) => "terminal renderer may depend only on models",
        (Role::Automation, _) => {
            "automation may not depend on product or test crates, which every recipe would recompile"
        }
        (Role::TestHarness | Role::Unclassified, _) => return None,
    })
}

/// Package edges across modules that the module rules forbid and the architecture accepts, each
/// with its reason.
const CROSS_MODULE_EDGES: &[(&str, &str)] = &[
    // An agent links the tasks of the pwf session that started it, so mimux bounds an agent's
    // tasks by pwf's session bound.
    ("mimux-models", "pwf-models"),
];

fn forbidden_package_edge(
    (source_name, source_module, source): (&str, Module, Role),
    (target_name, target_module, target): (&str, Module, Role),
    kind: DependencyKind,
) -> Option<&'static str> {
    if target_name == "mimux-test-features" {
        return (kind != DependencyKind::Development)
            .then_some("test feature unification requires a dev-dependency");
    }
    if CROSS_MODULE_EDGES.contains(&(source_name, target_name)) {
        return None;
    }
    forbidden_edge((source_module, source), (target_module, target))
}

/// The rule an edge between crates breaks. Inside a module the layer rules apply. Across modules,
/// the replica module depends on no other module, and another module's crate may depend on a
/// replica crate whose layer its own layer allows or shares, since modules implement the replica
/// module's ports. Other modules reach each other through application ports that process roots
/// implement, so only a process root or client depends on another module's crates; any crate may
/// place instrumentation, and a module's server library or client may reach the shared local
/// transport.
fn forbidden_edge(
    (source_module, source): (Module, Role),
    (target_module, target): (Module, Role),
) -> Option<&'static str> {
    if source_module == target_module
        || matches!(target, Role::Instrumentation | Role::LocalTransport)
    {
        return forbidden_rule(source, target);
    }
    if source_module == Module::Replica {
        return Some("the replica module may not depend on another module's crates");
    }
    if target_module == Module::Replica {
        if source == target && matches!(source, Role::Models | Role::Application | Role::Infra) {
            return None;
        }
        return forbidden_rule(source, target);
    }
    if !source.may_cross_modules() && source != Role::Unclassified {
        return Some("only process roots and clients may depend on another module's crates");
    }
    forbidden_rule(source, target)
}

fn allowed(source: Role, target: Role) -> bool {
    if target == Role::Instrumentation {
        return source != Role::Automation;
    }
    match source {
        Role::Models
        | Role::NativeService
        | Role::Migrator
        | Role::Instrumentation
        | Role::Unclassified => false,
        Role::BackendLibrary => target == Role::BackendLibrary,
        Role::LocalTransport | Role::Wire | Role::TerminalEngine | Role::Renderer => {
            target == Role::Models
        }
        Role::SharedAdapter => matches!(target, Role::Models | Role::Application),
        Role::Application => matches!(target, Role::Models | Role::Wire | Role::BackendLibrary),
        Role::Infra => matches!(
            target,
            Role::Models
                | Role::Wire
                | Role::Application
                | Role::BackendLibrary
                | Role::NativeService
                | Role::Migrator
                | Role::SharedAdapter
        ),
        Role::Server => matches!(
            target,
            Role::Models
                | Role::Wire
                | Role::Application
                | Role::Infra
                | Role::BackendLibrary
                | Role::ModuleServer
                | Role::LocalTransport
                | Role::SharedAdapter
        ),
        Role::ModuleServer => matches!(
            target,
            Role::Models
                | Role::Wire
                | Role::Application
                | Role::Infra
                | Role::BackendLibrary
                | Role::LocalTransport
        ),
        Role::Distribution => matches!(target, Role::Cli | Role::Mcp | Role::Server),
        Role::Transport => target == Role::Wire,
        Role::Frontend => matches!(
            target,
            Role::Models | Role::Wire | Role::Transport | Role::Frontend | Role::RpcClient
        ),
        Role::RpcClient => matches!(
            target,
            Role::Models
                | Role::Wire
                | Role::Transport
                | Role::Frontend
                | Role::RpcClient
                | Role::LocalTransport
        ),
        Role::Client => matches!(
            target,
            Role::Models | Role::Wire | Role::Transport | Role::Frontend | Role::RpcClient
        ),
        Role::Cli => matches!(
            target,
            Role::NativeService
                | Role::RpcClient
                | Role::Mcp
                | Role::Models
                | Role::Wire
                | Role::Frontend
        ),
        Role::Mcp => matches!(
            target,
            Role::Models | Role::Wire | Role::RpcClient | Role::Frontend | Role::SharedAdapter
        ),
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
                | Role::SharedAdapter
        ),
        Role::Automation => target == Role::Automation,
        Role::TestHarness => true,
    }
}

fn dependency_kinds(dependency: &cargo_metadata::NodeDep) -> Vec<DependencyKind> {
    if dependency.dep_kinds.is_empty() {
        vec![DependencyKind::Normal]
    } else {
        dependency
            .dep_kinds
            .iter()
            .map(|dependency| dependency.kind)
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
    External {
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
            Self::External {
                source,
                target,
                kind,
                rule,
            } => write!(
                formatter,
                "[external crate] {source} -> {target} ({kind}) -- {rule}"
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
    use cargo_metadata::DependencyKind;

    use super::{
        Module, Role, classify, forbidden_external_rule, forbidden_package_edge, forbidden_rule,
        module_of,
    };

    fn edge(source: &str, target: &str) -> Option<&'static str> {
        edge_of_kind(source, target, DependencyKind::Normal)
    }

    fn edge_of_kind(source: &str, target: &str, kind: DependencyKind) -> Option<&'static str> {
        forbidden_package_edge(
            (source, module_of(source), classify(source).unwrap()),
            (target, module_of(target), classify(target).unwrap()),
            kind,
        )
    }

    #[test]
    fn macro_feature_unification_stays_in_tests() {
        let helper = "mimux-test-features";
        assert_eq!(
            edge_of_kind("mimux-server", helper, DependencyKind::Development),
            None
        );
        for kind in [DependencyKind::Normal, DependencyKind::Build] {
            assert!(edge_of_kind("mimux-gui-tests", helper, kind).is_some());
        }
        assert!(edge_of_kind("mimux-server", "xtask", DependencyKind::Development).is_some());
    }

    #[test]
    fn modules_reach_the_replica_module_through_their_own_layers() {
        assert_eq!(module_of("mimux-replica-infra"), Module::Replica);
        for (source, target) in [
            ("mimux-models", "mimux-replica-models"),
            ("mimux-wire", "mimux-replica-models"),
            ("mimux-application", "mimux-replica-application"),
            ("mimux-infra", "mimux-replica-infra"),
            ("mimux-server", "mimux-replica-infra"),
            ("mimux-replica-infra", "mimux-replica-application"),
            ("gtl-infra", "mimux-replica-infra"),
        ] {
            assert_eq!(edge(source, target), None, "{source} -> {target}");
        }
        for (source, target) in [
            ("mimux-models", "mimux-replica-application"),
            ("mimux-application", "mimux-replica-infra"),
            ("mimux-replica-application", "mimux-models"),
            ("mimux-replica-infra", "mimux-infra"),
            ("mimux-replica-infra", "gtl-infra"),
        ] {
            assert!(edge(source, target).is_some(), "{source} -> {target}");
        }
    }

    #[test]
    fn only_process_roots_and_clients_reach_another_modules_crates() {
        for (source, target) in [
            ("mimux-server", "gtl-server"),
            ("mimux-server", "gtl-wire"),
            ("gtl-tests", "mimux-models"),
            ("mimux-models", "gtl-stage-trace"),
            ("mimux-models", "pwf-models"),
        ] {
            assert_eq!(edge(source, target), None, "{source} -> {target}");
        }
        for (source, target) in [
            ("gtl-application", "mimux-models"),
            ("pwf-models", "mimux-models"),
            ("mimux-wire", "pwf-models"),
            ("gtl-infra", "mimux-migrator"),
            ("mimux-infra", "gtl-infra"),
        ] {
            assert!(edge(source, target).is_some(), "{source} -> {target}");
        }
    }

    #[test]
    fn the_tasks_module_reaches_others_only_through_process_roots_and_the_replica_layer() {
        assert_eq!(module_of("pwf-server"), Module::Tasks);
        assert!(matches!(classify("pwf-server"), Some(Role::ModuleServer)));
        for (source, target) in [
            ("mimux-server", "pwf-server"),
            ("pwf-infra", "mimux-replica-application"),
            ("pwf-app", "pwf-mcp"),
            ("pwf-tests", "pwf-client"),
        ] {
            assert_eq!(edge(source, target), None, "{source} -> {target}");
        }
        for (source, target) in [
            ("pwf-infra", "mimux-migrator"),
            ("pwf-server", "pwf-client"),
            ("mimux-server", "pwf-client"),
            ("pwf-cli", "mimux-local-transport"),
        ] {
            assert!(edge(source, target).is_some(), "{source} -> {target}");
        }
    }

    #[test]
    fn installed_cli_uses_the_grpc_client_and_frontend_libraries_without_backend_crates() {
        let rpc_client = classify("mimux-client").unwrap();
        let terminal_ui = classify("gtl-tui").unwrap();
        assert!(forbidden_rule(Role::Cli, rpc_client).is_none());
        assert!(forbidden_rule(Role::Cli, terminal_ui).is_none());
        for target in [
            Role::Application,
            Role::Infra,
            Role::ModuleServer,
            Role::LocalTransport,
        ] {
            assert!(forbidden_rule(Role::Cli, target).is_some());
        }
    }

    #[test]
    fn git_module_packages_take_the_layer_roles_of_their_core_counterparts() {
        for (package, role) in [
            ("gtl-models", Role::Models),
            ("gtl-wire", Role::Wire),
            ("gtl-application", Role::Application),
            ("gtl-infra", Role::Infra),
            ("gtl-parser", Role::BackendLibrary),
            ("gtl-server", Role::ModuleServer),
            ("gtl-client", Role::RpcClient),
            ("gtl-cli", Role::Cli),
            ("gtl-tui", Role::Frontend),
            ("gtl-stage-trace", Role::Instrumentation),
        ] {
            assert!(classify(package) == Some(role), "{package}");
            assert_eq!(module_of(package), Module::Git);
        }
        assert_eq!(module_of("mimux-server"), Module::Core);
    }

    #[test]
    fn only_the_server_hosts_module_servers_which_compose_their_own_layers() {
        assert!(forbidden_rule(Role::Server, Role::ModuleServer).is_none());
        for source in [Role::Cli, Role::Infra, Role::RpcClient, Role::ModuleServer] {
            assert!(forbidden_rule(source, Role::ModuleServer).is_some());
        }
        for target in [
            Role::Models,
            Role::Wire,
            Role::Application,
            Role::Infra,
            Role::BackendLibrary,
            Role::LocalTransport,
        ] {
            assert!(forbidden_rule(Role::ModuleServer, target).is_none());
        }
        for target in [Role::RpcClient, Role::Cli, Role::Server] {
            assert!(forbidden_rule(Role::ModuleServer, target).is_some());
        }
    }

    #[test]
    fn local_transport_serves_servers_and_clients_and_depends_only_on_models() {
        for source in [Role::Server, Role::ModuleServer, Role::RpcClient] {
            assert!(forbidden_rule(source, Role::LocalTransport).is_none());
        }
        for source in [Role::Application, Role::Infra, Role::Frontend] {
            assert!(forbidden_rule(source, Role::LocalTransport).is_some());
        }
        assert!(forbidden_rule(Role::LocalTransport, Role::Models).is_none());
        for target in [Role::Wire, Role::Application, Role::RpcClient] {
            assert!(forbidden_rule(Role::LocalTransport, target).is_some());
        }
        assert!(edge("mimux-local-transport", "mimux-models").is_none());
        assert!(edge("mimux-local-transport", "pwf-models").is_some());
    }

    #[test]
    fn every_module_reaches_the_one_local_transport_through_its_server_and_clients() {
        assert_eq!(module_of("mimux-local-transport"), Module::Core);
        for source in ["gtl-server", "gtl-client", "pwf-server", "pwf-client"] {
            assert_eq!(edge(source, "mimux-local-transport"), None, "{source}");
        }
        for source in ["gtl-infra", "pwf-cli", "pwf-tui"] {
            assert!(edge(source, "mimux-local-transport").is_some(), "{source}");
        }
    }

    #[test]
    fn shared_adapters_serve_infra_and_process_roots_without_exposing_infra_to_clients() {
        for (source, target) in [
            ("mimux-infra", "mimux-codex-locks"),
            ("pwf-mcp", "mimux-codex-locks"),
            ("mimux-server", "mimux-wake-on-lan"),
            ("mimux-gui", "mimux-wake-on-lan"),
            ("mimux-wake-on-lan", "mimux-application"),
            ("mimux-wake-on-lan", "mimux-models"),
        ] {
            assert_eq!(edge(source, target), None, "{source} -> {target}");
        }
        for (source, target) in [
            ("mimux-codex-locks", "mimux-infra"),
            ("pwf-mcp", "mimux-infra"),
            ("pwf-infra", "mimux-codex-locks"),
            ("mimux-wake-on-lan", "mimux-infra"),
            ("mimux-wake-on-lan", "mimux-wire"),
            ("mimux-cli", "mimux-wake-on-lan"),
            ("mimux-browser", "mimux-wake-on-lan"),
            ("mimux-application", "mimux-wake-on-lan"),
        ] {
            assert!(edge(source, target).is_some(), "{source} -> {target}");
        }
        assert!(forbidden_external_rule(Role::SharedAdapter, "sqlx").is_some());
        assert!(forbidden_external_rule(Role::SharedAdapter, "tonic").is_some());
    }

    #[test]
    fn instrumentation_is_open_to_product_crates_and_depends_on_nothing() {
        for source in [Role::Models, Role::BackendLibrary, Role::Server, Role::Cli] {
            assert!(forbidden_rule(source, Role::Instrumentation).is_none());
        }
        assert!(forbidden_rule(Role::Automation, Role::Instrumentation).is_some());
        assert!(forbidden_rule(Role::Instrumentation, Role::Models).is_some());
    }

    #[test]
    fn external_rules_keep_frameworks_and_storage_out_of_inner_layers_and_clients() {
        for framework in ["sqlx", "tonic", "prost", "axum"] {
            assert!(forbidden_external_rule(Role::Models, framework).is_some());
        }
        assert!(forbidden_external_rule(Role::Application, "tonic").is_some());
        assert!(forbidden_external_rule(Role::Application, "sqlx").is_none());
        assert!(forbidden_external_rule(Role::Wire, "sqlx").is_some());
        assert!(forbidden_external_rule(Role::Wire, "tonic").is_none());
        assert!(forbidden_external_rule(Role::RpcClient, "sqlx").is_some());
        assert!(forbidden_external_rule(Role::Server, "sqlx").is_none());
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
    fn infrastructure_persists_wire_contracts_but_avoids_process_roots_and_rpc_clients() {
        assert!(forbidden_rule(Role::Infra, Role::Wire).is_none());
        for target in [Role::Cli, Role::Server, Role::RpcClient] {
            assert!(forbidden_rule(Role::Infra, target).is_some());
        }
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
