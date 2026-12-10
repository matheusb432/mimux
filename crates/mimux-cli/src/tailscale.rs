use std::{collections::BTreeMap, io, net::IpAddr};

use mimux_models::connections::{
    ConfiguredServerPort, TailscaleUnavailable, TailscaleUnavailableReason,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    process::{self, CommandOutput, CommandRunner},
};

const HTTPS_PORT: u16 = 443;
pub(crate) const MINIMUM_MAJOR_VERSION: u32 = 1;
pub(crate) const MINIMUM_MINOR_VERSION: u32 = 52;
const SCHEMA_VERSION: u8 = 1;

pub fn enable(
    port: ConfiguredServerPort,
    json: bool,
    runner: &CommandRunner,
) -> Result<Outcome, Error> {
    report_action(port, json, enable_mapping(port, runner))
}

pub fn status(
    port: ConfiguredServerPort,
    json: bool,
    runner: &CommandRunner,
) -> Result<Outcome, Error> {
    let state = match inspect_status(port, runner) {
        Ok(state) => state,
        Err(error) => TailscaleState::from_error(port.get(), error)?,
    };
    let code = state.exit_code();
    if json {
        return Outcome::json(code, &TailscaleReport::new(state));
    }
    Ok(Outcome::stdout(code, state.human_message()))
}

pub fn disable(
    port: ConfiguredServerPort,
    json: bool,
    runner: &CommandRunner,
) -> Result<Outcome, Error> {
    report_action(port, json, disable_mapping(port, runner))
}

/// Prints a successful action message, or with `json` the resulting state report.
///
/// JSON reports carry conflict and unavailable failures as typed states on stdout while keeping
/// their exit codes. Other failures remain stderr diagnostics.
fn report_action(
    port: ConfiguredServerPort,
    json: bool,
    result: Result<TailscaleAction, Error>,
) -> Result<Outcome, Error> {
    if !json {
        return result.map(|action| Outcome::success(action.message));
    }
    let (code, state) = match result {
        Ok(action) => (ExitCode::Success, action.state),
        Err(error) => {
            let state = TailscaleState::from_error(port.get(), error)?;
            (state.exit_code(), state)
        }
    };
    Outcome::json(code, &TailscaleReport::new(state))
}

fn enable_mapping(
    port: ConfiguredServerPort,
    runner: &CommandRunner,
) -> Result<TailscaleAction, Error> {
    let node = inspect_node(runner, true)?;
    let config = inspect_serve(runner)?;
    let target = match classify_mapping(&config, &node.dns_name, port)
        .map_err(|error| serve_conflict(&error))?
    {
        MappingState::Enabled { target } => {
            return Ok(TailscaleAction::enabled(
                "Tailscale access already enabled",
                port,
                node,
                target,
            ));
        }
        MappingState::Disabled => expected_target(port),
    };
    run_serve_mutation(
        runner,
        &[
            "serve".to_owned(),
            "--bg".to_owned(),
            format!("--https={HTTPS_PORT}"),
            "--set-path=/".to_owned(),
            target,
        ],
    )?;
    let updated = inspect_serve(runner)?;
    match classify_mapping(&updated, &node.dns_name, port)
        .map_err(|error| serve_conflict(&error))?
    {
        MappingState::Enabled { target } => Ok(TailscaleAction::enabled(
            "Tailscale access enabled",
            port,
            node,
            target,
        )),
        MappingState::Disabled => Err(Error::Unexpected(
            "Tailscale reported success but the Mimux Serve handler is absent".to_owned(),
        )),
    }
}

fn disable_mapping(
    port: ConfiguredServerPort,
    runner: &CommandRunner,
) -> Result<TailscaleAction, Error> {
    let node = inspect_node(runner, false)?;
    let config = inspect_serve(runner)?;
    if funnel_enabled_on_port(&config, HTTPS_PORT) {
        return Err(Error::Conflict(
            "Tailscale Funnel is enabled on port 443; Mimux will not modify a public handler"
                .to_owned(),
        ));
    }

    match root_ownership(&config, &node.dns_name, port) {
        RootOwnership::Absent => {
            return Ok(TailscaleAction::disabled(
                "Tailscale access already disabled",
                port,
            ));
        }
        RootOwnership::Foreign { target } => {
            return Err(Error::Conflict(format!(
                "the root HTTPS handler belongs to `{target}`; Mimux left it unchanged"
            )));
        }
        RootOwnership::Owned => {}
    }

    run_serve_mutation(
        runner,
        &[
            "serve".to_owned(),
            format!("--https={HTTPS_PORT}"),
            "--set-path=/".to_owned(),
            "off".to_owned(),
        ],
    )?;
    let updated = inspect_serve(runner)?;
    match root_ownership(&updated, &node.dns_name, port) {
        RootOwnership::Absent => Ok(TailscaleAction::disabled(
            "Tailscale access disabled; unrelated Serve handlers were preserved",
            port,
        )),
        RootOwnership::Owned => Err(Error::Unexpected(
            "Tailscale reported success but the Mimux root handler is still configured".to_owned(),
        )),
        RootOwnership::Foreign { target } => Err(Error::Conflict(format!(
            "the root HTTPS handler changed to `{target}` while Mimux was disabling access"
        ))),
    }
}

/// The mapping's state, or the prerequisite that keeps Tailscale from serving Mimux, such as
/// `MagicDNS` or HTTPS certificates being off.
pub(crate) fn inspect_status(
    port: ConfiguredServerPort,
    runner: &CommandRunner,
) -> Result<TailscaleState, Error> {
    let node = inspect_node(runner, true)?;
    let config = inspect_serve(runner)?;
    Ok(match classify_mapping(&config, &node.dns_name, port) {
        Ok(MappingState::Enabled { target }) => TailscaleState::Enabled {
            port: port.get(),
            url: node.https_url,
            target,
            addresses: node.addresses,
        },
        Ok(MappingState::Disabled) => TailscaleState::Disabled { port: port.get() },
        Err(conflict) => TailscaleState::Conflict {
            port: port.get(),
            reason: conflict.to_string(),
        },
    })
}

fn inspect_node(runner: &CommandRunner, require_https: bool) -> Result<NodeContext, Error> {
    let version = run_tailscale(runner, &["version".to_owned()])?;
    require_supported_version(&version.stdout)?;

    let output = run_tailscale(runner, &["status".to_owned(), "--json".to_owned()])?;
    let status: NodeStatusWire = serde_json::from_str(&output.stdout).map_err(|error| {
        Error::Unexpected(format!("parsing `tailscale status --json` failed: {error}"))
    })?;
    if status.backend_state != "Running" {
        return Err(unavailable(
            TailscaleUnavailableReason::NotConnected,
            format!(
                "Tailscale is not connected (state: {}); authenticate the host with `tailscale up`",
                status.backend_state
            ),
        ));
    }
    let node = status.node.ok_or_else(|| {
        unavailable(
            TailscaleUnavailableReason::NodeMissing,
            "Tailscale status does not identify the local node",
        )
    })?;
    if !node.online {
        return Err(unavailable(
            TailscaleUnavailableReason::NotConnected,
            "the local Tailscale node is offline; reconnect it and retry".to_owned(),
        ));
    }
    let dns_name = node.dns_name.trim_end_matches('.').trim().to_owned();
    if dns_name.is_empty() {
        return Err(unavailable(
            TailscaleUnavailableReason::DnsUnavailable,
            "the local Tailscale node has no MagicDNS name".to_owned(),
        ));
    }
    if require_https {
        if !status.tailnet.magic_dns_enabled {
            return Err(unavailable(
                TailscaleUnavailableReason::DnsUnavailable,
                "MagicDNS is disabled for this tailnet; enable it in the Tailscale DNS settings"
                    .to_owned(),
            ));
        }
        if !node.capabilities.contains_key("https") || status.cert_domains.is_empty() {
            return Err(unavailable(TailscaleUnavailableReason::HttpsUnavailable,
                "Tailscale HTTPS certificates are unavailable; enable HTTPS in the tailnet DNS settings"
                    .to_owned(),
            ));
        }
    }
    let addresses = node
        .tailscale_ips
        .into_iter()
        .flatten()
        .filter_map(|address| address.parse().ok())
        .collect();
    Ok(NodeContext {
        https_url: format!("https://{dns_name}"),
        dns_name,
        addresses,
    })
}

fn inspect_serve(runner: &CommandRunner) -> Result<ServeConfig, Error> {
    let output = run_tailscale(
        runner,
        &["serve".to_owned(), "status".to_owned(), "--json".to_owned()],
    )?;
    serde_json::from_str(&output.stdout).map_err(|error| {
        Error::Unexpected(format!(
            "parsing `tailscale serve status --json` failed: {error}"
        ))
    })
}

fn run_tailscale(runner: &CommandRunner, arguments: &[String]) -> Result<CommandOutput, Error> {
    let output = runner
        .run("tailscale", arguments, &[])
        .map_err(tailscale_process_error)?;
    if !output.status.success() {
        return Err(unavailable(
            TailscaleUnavailableReason::CommandFailed,
            format!(
                "`tailscale {}` failed: {}",
                arguments.join(" "),
                output.diagnostic()
            ),
        ));
    }
    Ok(output)
}

fn run_serve_mutation(runner: &CommandRunner, arguments: &[String]) -> Result<(), Error> {
    run_tailscale(runner, arguments).map_err(|error| match error {
        Error::TailscaleUnavailable(mut error) => {
            error.message.push_str(". Run the command as a Tailscale operator or ask the tailnet owner to grant Serve permission");
            Error::TailscaleUnavailable(error)
        }
        other => other,
    })?;
    Ok(())
}

fn tailscale_process_error(error: process::Error) -> Error {
    match error {
        process::Error::Spawn { source, .. } if source.kind() == io::ErrorKind::NotFound => {
            unavailable(
                TailscaleUnavailableReason::NotInstalled,
                "Tailscale is not installed or `tailscale` is not available on PATH".to_owned(),
            )
        }
        process::Error::Timeout { seconds, .. } => unavailable(
            TailscaleUnavailableReason::CommandTimedOut,
            format!("Tailscale commands did not finish within {seconds} seconds"),
        ),
        other => Error::Unexpected(format!("running Tailscale failed: {other}")),
    }
}

fn require_supported_version(output: &str) -> Result<(), Error> {
    let version = parse_version(output).ok_or_else(|| {
        Error::Unexpected("`tailscale version` returned an unrecognized version".to_owned())
    })?;
    if version < (MINIMUM_MAJOR_VERSION, MINIMUM_MINOR_VERSION) {
        return Err(unavailable(
            TailscaleUnavailableReason::VersionUnsupported,
            format!(
                "Tailscale {}.{} is too old; Mimux requires Tailscale \
                 {MINIMUM_MAJOR_VERSION}.{MINIMUM_MINOR_VERSION} or newer",
                version.0, version.1
            ),
        ));
    }
    Ok(())
}

fn parse_version(output: &str) -> Option<(u32, u32)> {
    let first_line = output.lines().next()?.trim();
    let version = first_line.trim_prefix('v');
    let mut components = version.split(['.', '-']);
    Some((
        components.next()?.parse().ok()?,
        components.next()?.parse().ok()?,
    ))
}

fn unavailable(reason: TailscaleUnavailableReason, message: impl Into<String>) -> Error {
    TailscaleUnavailable {
        reason,
        message: message.into(),
    }
    .into()
}

fn classify_mapping(
    config: &ServeConfig,
    dns_name: &str,
    port: ConfiguredServerPort,
) -> anyhow::Result<MappingState> {
    if funnel_enabled_on_port(config, HTTPS_PORT) {
        anyhow::bail!(
            "Tailscale Funnel is enabled on port 443; Mimux supports private Serve access only"
        );
    }

    let tcp = config.tcp.get(&HTTPS_PORT.to_string());
    let web_on_port = config
        .web
        .iter()
        .filter(|(host_port, _)| host_port_uses_port(host_port, HTTPS_PORT))
        .collect::<Vec<_>>();
    if tcp.is_none() && web_on_port.is_empty() {
        return Ok(MappingState::Disabled);
    }
    let Some(tcp) = tcp else {
        anyhow::bail!("port 443 has a web handler without an HTTPS listener");
    };
    if !tcp.is_exact_https() {
        anyhow::bail!("port 443 is configured for a non-Mimux TCP or HTTPS handler");
    }

    let expected_host_port = format!("{dns_name}:{HTTPS_PORT}");
    if web_on_port.len() != 1 || web_on_port[0].0.as_str() != expected_host_port {
        anyhow::bail!("port 443 is assigned to an unexpected Tailscale web host");
    }
    let web = web_on_port[0].1;
    if !web.extra.is_empty() || web.handlers.len() != 1 {
        anyhow::bail!("port 443 contains additional Serve handlers that Mimux will not overwrite");
    }
    let Some(root) = web.handlers.get("/") else {
        anyhow::bail!("port 443 does not map its root path to Mimux");
    };
    let Some(target) = root.proxy.as_deref() else {
        anyhow::bail!("the root HTTPS handler is not a reverse proxy");
    };
    if !root.extra.is_empty() {
        anyhow::bail!("the root HTTPS handler contains unsupported configuration");
    }
    if !target_is_mimux(target, port) {
        anyhow::bail!(
            "the root HTTPS handler targets `{target}` instead of `{}`",
            expected_target(port)
        );
    }
    Ok(MappingState::Enabled {
        target: target.to_owned(),
    })
}

fn serve_conflict(error: &anyhow::Error) -> Error {
    Error::Conflict(error.to_string())
}

fn root_ownership(
    config: &ServeConfig,
    dns_name: &str,
    port: ConfiguredServerPort,
) -> RootOwnership {
    let host_port = format!("{dns_name}:{HTTPS_PORT}");
    let Some(handler) = config
        .web
        .get(&host_port)
        .and_then(|web| web.handlers.get("/"))
    else {
        return RootOwnership::Absent;
    };
    let target = handler.proxy.as_deref().unwrap_or("non-proxy root handler");
    if handler.extra.is_empty() && target_is_mimux(target, port) {
        RootOwnership::Owned
    } else {
        RootOwnership::Foreign {
            target: target.to_owned(),
        }
    }
}

fn expected_target(port: ConfiguredServerPort) -> String {
    format!("http://127.0.0.1:{port}")
}

fn target_is_mimux(target: &str, port: ConfiguredServerPort) -> bool {
    let target = target.trim_suffix('/');
    target == expected_target(port) || target == format!("http://localhost:{port}")
}

fn host_port_uses_port(host_port: &str, port: u16) -> bool {
    host_port
        .rsplit_once(':')
        .and_then(|(_, candidate)| candidate.parse::<u16>().ok())
        == Some(port)
}

fn funnel_enabled_on_port(config: &ServeConfig, port: u16) -> bool {
    config.allow_funnel.as_object().is_some_and(|entries| {
        entries.iter().any(|(host_port, enabled)| {
            host_port_uses_port(host_port, port) && enabled.as_bool() == Some(true)
        })
    })
}

struct NodeContext {
    dns_name: String,
    https_url: String,
    /// The addresses Tailscale gave this machine, which the server listens on for streams while
    /// Serve maps it.
    addresses: Vec<IpAddr>,
}

#[derive(Deserialize)]
struct NodeStatusWire {
    #[serde(rename = "BackendState", default)]
    backend_state: String,
    #[serde(rename = "Self")]
    node: Option<SelfNodeWire>,
    #[serde(rename = "CurrentTailnet", default)]
    tailnet: TailnetWire,
    #[serde(rename = "CertDomains", default)]
    cert_domains: Vec<String>,
}

#[derive(Deserialize)]
struct SelfNodeWire {
    #[serde(rename = "Online", default)]
    online: bool,
    #[serde(rename = "DNSName", default)]
    dns_name: String,
    #[serde(rename = "TailscaleIPs", default)]
    tailscale_ips: Option<Vec<String>>,
    #[serde(rename = "CapMap", default)]
    capabilities: BTreeMap<String, Value>,
}

#[derive(Default, Deserialize)]
struct TailnetWire {
    #[serde(rename = "MagicDNSEnabled", default)]
    magic_dns_enabled: bool,
}

#[derive(Default, Deserialize)]
struct ServeConfig {
    #[serde(rename = "TCP", default)]
    tcp: BTreeMap<String, TcpHandler>,
    #[serde(rename = "Web", default)]
    web: BTreeMap<String, WebServer>,
    #[serde(rename = "AllowFunnel", default)]
    allow_funnel: Value,
}

#[derive(Default, Deserialize)]
struct TcpHandler {
    #[serde(rename = "HTTPS")]
    https: Option<bool>,
    #[serde(rename = "TCPForward")]
    tcp_forward: Option<String>,
    #[serde(rename = "TerminateTLS")]
    terminate_tls: Option<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl TcpHandler {
    fn is_exact_https(&self) -> bool {
        self.https == Some(true)
            && self.tcp_forward.is_none()
            && self.terminate_tls.is_none()
            && self.extra.is_empty()
    }
}

#[derive(Default, Deserialize)]
struct WebServer {
    #[serde(rename = "Handlers", default)]
    handlers: BTreeMap<String, WebHandler>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Default, Deserialize)]
struct WebHandler {
    #[serde(rename = "Proxy")]
    proxy: Option<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

enum MappingState {
    Enabled { target: String },
    Disabled,
}

enum RootOwnership {
    Absent,
    Owned,
    Foreign { target: String },
}

/// Completed enable or disable action with its human message and resulting state.
struct TailscaleAction {
    message: String,
    state: TailscaleState,
}

impl TailscaleAction {
    fn enabled(
        summary: &str,
        port: ConfiguredServerPort,
        node: NodeContext,
        target: String,
    ) -> Self {
        Self {
            message: format!("{summary}: {} -> {target}", node.https_url),
            state: TailscaleState::Enabled {
                port: port.get(),
                url: node.https_url,
                target,
                addresses: node.addresses,
            },
        }
    }

    fn disabled(message: &str, port: ConfiguredServerPort) -> Self {
        Self {
            message: message.to_owned(),
            state: TailscaleState::Disabled { port: port.get() },
        }
    }
}

#[derive(Serialize)]
struct TailscaleReport {
    schema_version: u8,
    #[serde(flatten)]
    state: TailscaleState,
}

impl TailscaleReport {
    const fn new(state: TailscaleState) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            state,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum TailscaleState {
    Enabled {
        port: u16,
        url: String,
        target: String,
        addresses: Vec<IpAddr>,
    },
    Disabled {
        port: u16,
    },
    Conflict {
        port: u16,
        reason: String,
    },
    Unavailable {
        port: u16,
        code: &'static str,
        reason: String,
    },
}

impl TailscaleState {
    /// Reports conflict and unavailable failures as states; other errors stay failures.
    fn from_error(port: u16, error: Error) -> Result<Self, Error> {
        match error {
            Error::TailscaleUnavailable(error) => Ok(Self::Unavailable {
                port,
                code: error.reason.code(),
                reason: error.message,
            }),
            Error::Conflict(reason) => Ok(Self::Conflict { port, reason }),
            other => Err(other),
        }
    }

    const fn exit_code(&self) -> ExitCode {
        match self {
            Self::Enabled { .. } => ExitCode::Success,
            Self::Disabled { .. } => ExitCode::Inactive,
            Self::Conflict { .. } => ExitCode::Conflict,
            Self::Unavailable { .. } => ExitCode::Unavailable,
        }
    }

    fn human_message(&self) -> String {
        match self {
            Self::Enabled {
                port, url, target, ..
            } => format!(
                "Tailscale access: enabled\nURL: {url}\nHandler: HTTPS :443 / -> {target}\nMimux port: {port}"
            ),
            Self::Disabled { port } => format!(
                "Tailscale access: disabled\nMimux port: {port}\nEnable with `mimux tailscale enable`"
            ),
            Self::Conflict { port, reason } => {
                format!("Tailscale access: conflict\nMimux port: {port}\nReason: {reason}")
            }
            Self::Unavailable { port, reason, .. } => {
                format!("Tailscale access: unavailable\nMimux port: {port}\nReason: {reason}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(body: &str) -> ServeConfig {
        serde_json::from_str(body).unwrap()
    }

    #[test]
    fn exact_and_legacy_localhost_targets_are_enabled() {
        for target in ["http://127.0.0.1:7681", "http://localhost:7681"] {
            let body = format!(
                r#"{{"TCP":{{"443":{{"HTTPS":true}}}},"Web":{{"box.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"{target}"}}}}}}}}}}"#
            );
            assert!(matches!(
                classify_mapping(
                    &config(&body),
                    "box.ts.net",
                    ConfiguredServerPort::try_new(7681).unwrap()
                ),
                Ok(MappingState::Enabled { .. })
            ));
        }
    }

    #[test]
    fn additional_path_is_a_status_conflict_but_root_remains_owned() {
        let value = config(
            r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"box.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:7681"},"/other":{"Proxy":"http://127.0.0.1:9000"}}}}}"#,
        );
        assert!(
            classify_mapping(
                &value,
                "box.ts.net",
                ConfiguredServerPort::try_new(7681).unwrap()
            )
            .is_err()
        );
        assert!(matches!(
            root_ownership(
                &value,
                "box.ts.net",
                ConfiguredServerPort::try_new(7681).unwrap()
            ),
            RootOwnership::Owned
        ));
    }

    #[test]
    fn other_ports_and_named_services_do_not_conflict() {
        let value = config(
            r#"{"TCP":{"8443":{"HTTPS":true}},"Web":{"box.ts.net:8443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:9000"}}}},"Services":{"svc:other":{"TCP":{"443":{"HTTPS":true}}}}}"#,
        );
        assert!(matches!(
            classify_mapping(
                &value,
                "box.ts.net",
                ConfiguredServerPort::try_new(7681).unwrap()
            ),
            Ok(MappingState::Disabled)
        ));
    }

    #[test]
    fn tcp_forward_and_funnel_on_443_are_conflicts() {
        let forward = config(r#"{"TCP":{"443":{"TCPForward":"127.0.0.1:22"}}}"#);
        assert!(
            classify_mapping(
                &forward,
                "box.ts.net",
                ConfiguredServerPort::try_new(7681).unwrap()
            )
            .is_err()
        );

        let funnel = config(r#"{"AllowFunnel":{"box.ts.net:443":true}}"#);
        assert!(
            classify_mapping(
                &funnel,
                "box.ts.net",
                ConfiguredServerPort::try_new(7681).unwrap()
            )
            .is_err()
        );
    }

    #[test]
    fn version_parser_accepts_current_and_rejects_old_versions() {
        assert_eq!(
            parse_version("1.102.2\n  tailscale commit: abc"),
            Some((1, 102))
        );
        assert!(require_supported_version("1.52.0").is_ok());
        assert!(matches!(
            require_supported_version("1.51.1"),
            Err(Error::TailscaleUnavailable(TailscaleUnavailable {
                reason: TailscaleUnavailableReason::VersionUnsupported,
                ..
            }))
        ));
    }
}
