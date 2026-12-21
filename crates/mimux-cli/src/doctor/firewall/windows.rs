//! Windows Defender Firewall, which asks an administrator about each new server executable that
//! listens beyond loopback, and keeps blocking it when the prompt is dismissed. Each network
//! profile, Domain, Private or Public, has its own firewall state and rules, and a phone reaches
//! the server through the network of one of them. Windows gives a network it has not been told to
//! trust, such as café Wi-Fi, the Public profile, so the check asks for the port on the other
//! profiles and suggests making a network private rather than opening the port on every public one.

use std::{fmt, path::Path};

use mimux_models::connections::ConfiguredServerPort;
use serde::Deserialize;

use crate::doctor::report::{Check, CheckId};

const FIREWALL: &str = "Windows Defender Firewall";

#[cfg(target_os = "windows")]
pub(super) fn check(port: ConfiguredServerPort, server: Option<&Path>) -> Check {
    let Some(server) = server else {
        return Check::skip(
            CheckId::Firewall,
            "Waits on the Server executable check, since the firewall's rules name the program.",
        );
    };
    windows_check(port, server, read_firewall())
}

/// Every rule in force with its program, package, service and port filters, each profile's
/// firewall state, and the networks this machine is on, which `Get-NetFirewall*` and
/// `Get-NetConnectionProfile` report as text rather than as localized names.
#[cfg(target_os = "windows")]
fn read_firewall() -> Result<WindowsFirewall, String> {
    const POWERSHELL_DURATION_MAX: std::time::Duration = std::time::Duration::from_secs(30);
    // Windows PowerShell writes in the console's code page unless told otherwise, which loses the
    // characters of a path outside it; without a console it keeps that code page. A store app's
    // rule can name its package on the rule alone, with an empty application filter. Filters
    // carry their rule's ID as InstanceID; reading every filter at once and joining them here
    // avoids one query per rule.
    const SCRIPT: &str = r"$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false) } catch {}
$applications = @{}
Get-NetFirewallApplicationFilter -All -PolicyStore ActiveStore | ForEach-Object { $applications[$_.InstanceID] = $_ }
$services = @{}
Get-NetFirewallServiceFilter -All -PolicyStore ActiveStore | ForEach-Object { $services[$_.InstanceID] = [string]$_.Service }
$ports = @{}
Get-NetFirewallPortFilter -All -PolicyStore ActiveStore | ForEach-Object { $ports[$_.InstanceID] = $_ }
$rules = @(Get-NetFirewallRule -All -PolicyStore ActiveStore | ForEach-Object {
  $application = $applications[$_.Name]
  $port = $ports[$_.Name]
  [pscustomobject]@{
    Name = [string]$_.Name
    Enabled = ([string]$_.Enabled -eq 'True')
    Direction = [string]$_.Direction
    Action = [string]$_.Action
    Profile = [string]$_.Profile
    Program = [Environment]::ExpandEnvironmentVariables([string]$application.Program)
    Package = $(if ($application.Package) { [string]$application.Package } else { [string]$_.PackageFamilyName })
    Service = [string]$services[$_.Name]
    Protocol = [string]$port.Protocol
    LocalPort = @($port.LocalPort | Where-Object { $null -ne $_ } | ForEach-Object { [string]$_ })
  }
})
$profiles = @(Get-NetFirewallProfile -All -PolicyStore ActiveStore | ForEach-Object {
  [pscustomobject]@{ Name = [string]$_.Name; Enabled = ([string]$_.Enabled -eq 'True') }
})
$networks = @(Get-NetConnectionProfile -ErrorAction SilentlyContinue | ForEach-Object {
  [pscustomobject]@{ Interface = [string]$_.InterfaceAlias; Category = [string]$_.NetworkCategory }
})
ConvertTo-Json -Compress -Depth 4 -InputObject ([pscustomobject]@{ Profiles = $profiles; Networks = $networks; Rules = $rules })";
    let output = crate::process::CommandRunner::new(POWERSHELL_DURATION_MAX)
        .run(
            "powershell.exe",
            &[
                "-NoProfile".to_owned(),
                "-NonInteractive".to_owned(),
                "-Command".to_owned(),
                SCRIPT.to_owned(),
            ],
            &[],
        )
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(output.diagnostic());
    }
    parse_firewall(&output.stdout)
}

/// What the PowerShell script printed, which can start with a byte order mark.
fn parse_firewall(output: &str) -> Result<WindowsFirewall, String> {
    serde_json::from_str(output.trim_start_matches('\u{feff}')).map_err(|error| error.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WindowsFirewall {
    profiles: Vec<FirewallProfile>,
    networks: Vec<Network>,
    rules: Vec<FirewallRule>,
}

impl WindowsFirewall {
    /// The profiles whose firewall stands between a phone and the server: those of the networks
    /// this machine is on with their firewall on, or, while it is on no network, every profile
    /// with its firewall on.
    fn guarding_profiles(&self) -> Vec<NetworkProfile> {
        let firewall_on = |profile: &NetworkProfile| {
            self.profiles
                .iter()
                .find(|state| state.name == *profile)
                .is_none_or(|state| state.enabled)
        };
        let mut guarding: Vec<NetworkProfile> = if self.networks.is_empty() {
            NetworkProfile::ALL
                .into_iter()
                .filter(firewall_on)
                .collect()
        } else {
            self.networks
                .iter()
                .map(|network| network.category)
                .filter(firewall_on)
                .collect()
        };
        guarding.sort_unstable();
        guarding.dedup();
        guarding
    }

    /// The interfaces of the networks this machine is on with `profile`.
    fn interfaces_on(&self, profile: NetworkProfile) -> Vec<&str> {
        self.networks
            .iter()
            .filter(|network| network.category == profile)
            .map(|network| network.interface.as_str())
            .collect()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct FirewallProfile {
    name: NetworkProfile,
    enabled: bool,
}

/// A network this machine is connected to.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Network {
    /// The network adapter's name, which `Set-NetConnectionProfile -InterfaceAlias` takes.
    interface: String,
    category: NetworkProfile,
}

/// A network profile, as a firewall profile names it and as a network's category does.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
enum NetworkProfile {
    #[serde(alias = "DomainAuthenticated")]
    Domain,
    Private,
    Public,
}

impl NetworkProfile {
    const ALL: [Self; 3] = [Self::Domain, Self::Private, Self::Public];

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|profile| profile.to_string() == name)
    }
}

impl fmt::Display for NetworkProfile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Domain => "Domain",
            Self::Private => "Private",
            Self::Public => "Public",
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct FirewallRule {
    /// The rule's ID, which `Remove-NetFirewallRule -Name` takes.
    name: String,
    enabled: bool,
    direction: RuleDirection,
    action: RuleAction,
    profile: RuleProfiles,
    program: RuleProgram,
    package: PackageOrServiceFilter,
    service: PackageOrServiceFilter,
    protocol: RuleProtocol,
    local_port: Vec<LocalPorts>,
}

impl FirewallRule {
    /// Whether the rule takes part in admitting a datagram for `server` on `port`.
    fn governs(&self, server: &Path, port: ConfiguredServerPort) -> bool {
        self.enabled
            && self.direction == RuleDirection::Inbound
            && self.program.includes(server)
            && self.package == PackageOrServiceFilter::Any
            && self.service == PackageOrServiceFilter::Any
            && self.protocol.includes_udp()
            && self
                .local_port
                .iter()
                .any(|ports| ports.include(port.get()))
    }

    fn covers(&self, action: RuleAction, profile: NetworkProfile) -> bool {
        self.action == action && self.profile.include(profile)
    }
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
enum RuleDirection {
    Inbound,
    Outbound,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
enum RuleAction {
    Allow,
    Block,
    #[serde(other)]
    NotConfigured,
}

/// The profiles a rule applies to, which `Get-NetFirewallRule` writes as `Any` or as names such
/// as `Domain, Private`; a name that is no network profile, such as `NotApplicable`, adds none.
#[derive(Debug, Deserialize)]
#[serde(from = "String")]
struct RuleProfiles(Vec<NetworkProfile>);

impl From<String> for RuleProfiles {
    fn from(text: String) -> Self {
        if text.trim() == "Any" {
            return Self(NetworkProfile::ALL.to_vec());
        }
        Self(
            text.split(',')
                .filter_map(|name| NetworkProfile::from_name(name.trim()))
                .collect(),
        )
    }
}

impl RuleProfiles {
    fn include(&self, profile: NetworkProfile) -> bool {
        self.0.contains(&profile)
    }
}

/// The program a rule applies to; a rule without one applies to every program.
#[derive(Debug, Deserialize)]
#[serde(from = "String")]
enum RuleProgram {
    Any,
    /// The program's path, with its environment variables expanded.
    Path(String),
}

impl From<String> for RuleProgram {
    fn from(text: String) -> Self {
        if text.is_empty() || text == "Any" {
            Self::Any
        } else {
            Self::Path(text)
        }
    }
}

impl RuleProgram {
    /// Windows compares paths without regard to case.
    fn includes(&self, server: &Path) -> bool {
        match self {
            Self::Any => true,
            Self::Path(path) => path.chars().flat_map(char::to_lowercase).eq(server
                .to_string_lossy()
                .chars()
                .flat_map(char::to_lowercase)),
        }
    }
}

/// A rule's package or service filter: `Any`, or a store app's package or a Windows service, or
/// every one of either, which a rule for mimux-server, a plain program, never names.
#[derive(Debug, Deserialize, Eq, PartialEq)]
#[serde(from = "String")]
enum PackageOrServiceFilter {
    Any,
    Limited,
}

impl From<String> for PackageOrServiceFilter {
    fn from(text: String) -> Self {
        if text.is_empty() || text == "Any" {
            Self::Any
        } else {
            Self::Limited
        }
    }
}

/// A rule's protocol, which is a name or an IANA protocol number.
#[derive(Debug, Deserialize)]
#[serde(from = "String")]
enum RuleProtocol {
    Any,
    Udp,
    Other,
}

impl From<String> for RuleProtocol {
    fn from(text: String) -> Self {
        match text.as_str() {
            "Any" => Self::Any,
            "UDP" | "17" => Self::Udp,
            _ => Self::Other,
        }
    }
}

impl RuleProtocol {
    const fn includes_udp(&self) -> bool {
        matches!(self, Self::Any | Self::Udp)
    }
}

/// One entry of a rule's `LocalPort`: `Any`, a port, a range such as `7000-8000`, or a keyword
/// such as `RPC` that Windows resolves to ports of its own services.
#[derive(Debug, Deserialize)]
#[serde(from = "String")]
enum LocalPorts {
    Any,
    Range { first: u16, last: u16 },
    Keyword,
}

impl From<String> for LocalPorts {
    fn from(text: String) -> Self {
        let text = text.trim();
        if text == "Any" {
            return Self::Any;
        }
        let (first, last) = text.split_once('-').unwrap_or((text, text));
        match (first.trim().parse(), last.trim().parse()) {
            (Ok(first), Ok(last)) => Self::Range { first, last },
            _ => Self::Keyword,
        }
    }
}

impl LocalPorts {
    fn include(&self, port: u16) -> bool {
        match self {
            Self::Any => true,
            Self::Range { first, last } => (*first..=*last).contains(&port),
            Self::Keyword => false,
        }
    }
}

/// `word` as one single-quoted PowerShell string. PowerShell also reads the typographic single
/// quotes U+2018 to U+201B as quotes, so each of those is doubled as an ASCII one is.
fn powershell_quoted(word: impl fmt::Display) -> String {
    let mut quoted = String::from("'");
    for character in word.to_string().chars() {
        if matches!(character, '\'' | '\u{2018}'..='\u{201b}') {
            quoted.push(character);
        }
        quoted.push(character);
    }
    quoted.push('\'');
    quoted
}

/// "A", "A and B", or "A, B and C".
fn listed(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [word] => word.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// "the Private network profile", or "the Domain and Private network profiles".
fn profile_names(profiles: &[NetworkProfile]) -> String {
    let names: Vec<String> = profiles.iter().map(ToString::to_string).collect();
    match names.as_slice() {
        [] => "no network profile".to_owned(),
        [name] => format!("the {name} network profile"),
        names => format!("the {} network profiles", listed(names)),
    }
}

/// The command that lets UDP `port` reach `server` on `profiles`.
fn allow_command(server: &Path, port: ConfiguredServerPort, profiles: &[NetworkProfile]) -> String {
    let profiles: Vec<String> = profiles.iter().map(ToString::to_string).collect();
    format!(
        "New-NetFirewallRule -DisplayName 'Mimux terminals' -Direction Inbound -Program {} \
         -Protocol UDP -LocalPort {port} -Action Allow -Profile {}",
        powershell_quoted(server.display()),
        profiles.join(",")
    )
}

/// A block rule wins over any allow rule, as Windows applies them, and a phone reaches the server
/// only through a network whose profile admits the port. The port is asked for on the Domain and
/// Private profiles only, since the Public one covers every network Windows does not trust.
fn windows_check(
    port: ConfiguredServerPort,
    server: &Path,
    firewall: Result<WindowsFirewall, String>,
) -> Check {
    let firewall = match firewall {
        Ok(firewall) => firewall,
        Err(reason) => {
            return Check::warn(
                CheckId::Firewall,
                format!("{FIREWALL}'s rules cannot be read: {reason}"),
                format!(
                    "In an administrator PowerShell, run `mimux doctor` again, or allow the port \
                     with `{}`.",
                    allow_command(server, port, &[NetworkProfile::Private])
                ),
            );
        }
    };
    let guarding = firewall.guarding_profiles();
    let public_interfaces = if guarding.contains(&NetworkProfile::Public) {
        firewall.interfaces_on(NetworkProfile::Public)
    } else {
        Vec::new()
    };
    let trusted: Vec<NetworkProfile> = guarding
        .into_iter()
        .filter(|profile| *profile != NetworkProfile::Public)
        .collect();
    if trusted.is_empty() && public_interfaces.is_empty() {
        return Check::pass(
            CheckId::Firewall,
            format!("{FIREWALL} is off on the networks this machine is on."),
        );
    }
    let governing: Vec<&FirewallRule> = firewall
        .rules
        .iter()
        .filter(|rule| rule.governs(server, port))
        .collect();
    let covered = |action: RuleAction, profile: NetworkProfile| {
        governing.iter().any(|rule| rule.covers(action, profile))
    };
    let admitted = |profile: NetworkProfile| {
        covered(RuleAction::Allow, profile) && !covered(RuleAction::Block, profile)
    };
    let (allowed, unallowed): (Vec<NetworkProfile>, Vec<NetworkProfile>) = trusted
        .iter()
        .partition(|profile| covered(RuleAction::Allow, **profile));
    let blocking: Vec<&FirewallRule> = governing
        .iter()
        .copied()
        .filter(|rule| {
            trusted
                .iter()
                .any(|profile| rule.covers(RuleAction::Block, *profile))
        })
        .collect();
    if !blocking.is_empty() {
        return blocked_check(port, server, &blocking, &unallowed);
    }
    if !unallowed.is_empty() {
        return allowance_check(port, server, &allowed, &unallowed);
    }
    if !public_interfaces.is_empty() && !admitted(NetworkProfile::Public) {
        return public_check(
            port,
            server,
            &public_interfaces,
            admitted(NetworkProfile::Private),
        );
    }
    let mut admitting = allowed;
    if !public_interfaces.is_empty() {
        admitting.push(NetworkProfile::Public);
    }
    Check::pass(
        CheckId::Firewall,
        format!(
            "{FIREWALL} lets UDP port {port} reach `{}` on {}.",
            server.display(),
            profile_names(&admitting)
        ),
    )
}

/// The rules in `blocking` keep the port closed, and those `unallowed` would stay closed without
/// them.
fn blocked_check(
    port: ConfiguredServerPort,
    server: &Path,
    blocking: &[&FirewallRule],
    unallowed: &[NetworkProfile],
) -> Check {
    let names: Vec<String> = blocking
        .iter()
        .map(|rule| powershell_quoted(&rule.name))
        .collect();
    let allow = if unallowed.is_empty() {
        String::new()
    } else {
        format!(
            ", then allow the port with `{}`",
            allow_command(server, port, unallowed)
        )
    };
    Check::fail(
        CheckId::Firewall,
        format!(
            "A {FIREWALL} rule blocks UDP port {port} for `{}`, as dismissing the firewall's \
             prompt about it leaves, so phones cannot open terminals.",
            server.display()
        ),
        format!(
            "In an administrator PowerShell, remove the blocking rules with \
             `Remove-NetFirewallRule -Name {}`{allow}.",
            names.join(",")
        ),
    )
}

/// Allow rules admit the port on the profiles `allowed`, but not on those `unallowed`.
fn allowance_check(
    port: ConfiguredServerPort,
    server: &Path,
    allowed: &[NetworkProfile],
    unallowed: &[NetworkProfile],
) -> Check {
    let fix = format!(
        "In an administrator PowerShell, run `{}`.",
        allow_command(server, port, unallowed)
    );
    if allowed.is_empty() {
        return Check::fail(
            CheckId::Firewall,
            format!(
                "No {FIREWALL} rule lets UDP port {port} reach `{}` on {}, so phones cannot open \
                 terminals until an administrator allows it.",
                server.display(),
                profile_names(unallowed)
            ),
            fix,
        );
    }
    Check::warn(
        CheckId::Firewall,
        format!(
            "{FIREWALL} lets UDP port {port} reach `{}` on {}, but not on {}, which another of \
             this machine's networks uses, so phones on that network cannot open terminals.",
            server.display(),
            profile_names(allowed),
            profile_names(unallowed)
        ),
        fix,
    )
}

/// The port is closed on the Public profile of the networks on `interfaces`, and open on the
/// Private one when `private_admitted`.
fn public_check(
    port: ConfiguredServerPort,
    server: &Path,
    interfaces: &[&str],
    private_admitted: bool,
) -> Check {
    let named: Vec<String> = interfaces
        .iter()
        .map(|interface| format!("`{interface}`"))
        .collect();
    let networks = if interfaces.len() == 1 {
        format!("the network on {}", listed(&named))
    } else {
        format!("the networks on {}", listed(&named))
    };
    let quoted: Vec<String> = interfaces.iter().map(powershell_quoted).collect();
    let allow = if private_admitted {
        String::new()
    } else {
        format!(
            ", then allow the port on private networks with `{}`",
            allow_command(server, port, &[NetworkProfile::Private])
        )
    };
    Check::warn(
        CheckId::Firewall,
        format!(
            "{FIREWALL} keeps UDP port {port} closed to `{}` on the Public network profile, \
             which Windows gives {networks}, so phones there cannot open terminals. Opening the \
             port on the Public profile would open it on every network Windows does not trust, \
             such as café Wi-Fi.",
            server.display()
        ),
        format!(
            "If phones reach this machine over {networks}, mark it private in an administrator \
             PowerShell with `Set-NetConnectionProfile -InterfaceAlias {} -NetworkCategory Private`\
             {allow}.",
            quoted.join(",")
        ),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::doctor::report::CheckStatus;

    const SERVER: &str = r"C:\Users\someone\.cargo\bin\mimux-server.exe";

    fn port() -> ConfiguredServerPort {
        ConfiguredServerPort::try_new(7681).unwrap()
    }

    /// An enabled inbound rule that allows UDP port 7681 to the server on every profile, with
    /// `changes` applied to its fields.
    fn rule(changes: &Value) -> Value {
        let mut rule = json!({
            "Name": "{1F2E3D4C-0000-4000-8000-000000000001}",
            "Enabled": true,
            "Direction": "Inbound",
            "Action": "Allow",
            "Profile": "Any",
            "Program": SERVER,
            "Package": "",
            "Service": "Any",
            "Protocol": "UDP",
            "LocalPort": ["7681"]
        });
        for (field, value) in changes.as_object().unwrap() {
            rule[field] = value.clone();
        }
        rule
    }

    fn network(interface: &str, category: &str) -> Value {
        json!({"Interface": interface, "Category": category})
    }

    /// A firewall on for every profile, read as the PowerShell script prints it.
    fn firewall(networks: &[Value], rules: &[Value]) -> Result<WindowsFirewall, String> {
        let printed = json!({
            "Profiles": [
                {"Name": "Domain", "Enabled": true},
                {"Name": "Private", "Enabled": true},
                {"Name": "Public", "Enabled": true}
            ],
            "Networks": networks,
            "Rules": rules
        });
        parse_firewall(&format!("\u{feff}{printed}"))
    }

    fn checked(networks: &[Value], rules: &[Value]) -> Check {
        windows_check(port(), Path::new(SERVER), firewall(networks, rules))
    }

    fn private() -> Value {
        network("Ethernet", "Private")
    }

    #[test]
    fn a_rule_allowing_the_udp_port_to_the_server_or_to_any_program_passes() {
        for changes in [
            json!({}),
            json!({"LocalPort": ["Any"]}),
            json!({"LocalPort": ["RPC", "7000-8000"]}),
            json!({"Protocol": "Any"}),
            json!({"Program": SERVER.to_uppercase()}),
            json!({"Program": "Any"}),
            json!({"Profile": "Private, Public"}),
            json!({"Profile": "Private, NotApplicable"}),
        ] {
            let check = checked(&[private()], &[rule(&changes)]);

            assert_eq!(check.status(), CheckStatus::Pass, "{changes}: {check:?}");
        }
    }

    #[test]
    fn a_rule_naming_a_non_ascii_server_path_in_other_letter_cases_applies_to_it() {
        let server = r"C:\Users\José Müller\.cargo\bin\mimux-server.exe";
        let rule = rule(&json!({"Program": server.to_uppercase()}));

        let check = windows_check(port(), Path::new(server), firewall(&[private()], &[rule]));

        assert_eq!(check.status(), CheckStatus::Pass, "{check:?}");
    }

    #[test]
    fn a_block_rule_a_dismissed_prompt_left_fails_even_beside_an_allow_rule() {
        let check = checked(
            &[private()],
            &[
                rule(&json!({})),
                rule(&json!({
                    "Name": "UDP Query User{0000}C:\\it’s\\mimux-server.exe",
                    "Action": "Block",
                    "Protocol": "Any",
                    "LocalPort": ["Any"]
                })),
            ],
        );

        assert_eq!(check.status(), CheckStatus::Fail);
        assert!(
            check.fix().unwrap().contains(
                "`Remove-NetFirewallRule -Name 'UDP Query User{0000}C:\\it’’s\\mimux-server.exe'`"
            ),
            "{check:?}"
        );
    }

    #[test]
    fn rules_limited_to_a_store_app_or_a_service_do_not_apply_to_the_server() {
        let block_for_a_service = rule(&json!({
            "Action": "Block",
            "Program": "Any",
            "Service": "Dnscache",
            "Protocol": "Any",
            "LocalPort": ["Any"]
        }));
        assert_eq!(
            checked(&[private()], &[rule(&json!({})), block_for_a_service]).status(),
            CheckStatus::Pass
        );

        for allow_for_an_app in [
            json!({"Program": "Any", "Package": "S-1-15-2-1", "Protocol": "Any", "LocalPort": ["Any"]}),
            json!({"Program": "Any", "Package": "*"}),
            json!({"Program": "Any", "Service": "*"}),
        ] {
            let check = checked(&[private()], &[rule(&allow_for_an_app)]);

            assert_eq!(
                check.status(),
                CheckStatus::Fail,
                "{allow_for_an_app}: {check:?}"
            );
        }
    }

    #[test]
    fn without_a_rule_admitting_the_port_the_fix_adds_one_for_the_networks_profile() {
        for changes in [
            json!({"Protocol": "TCP"}),
            json!({"Enabled": false}),
            json!({"Direction": "Outbound"}),
            json!({"LocalPort": ["8000-9000"]}),
            json!({"Program": r"C:\Program Files\Other\other.exe"}),
            json!({"Profile": "Public"}),
            json!({"Profile": "NotApplicable"}),
            json!({"Action": "NotConfigured"}),
        ] {
            let check = checked(&[private()], &[rule(&changes)]);

            assert_eq!(check.status(), CheckStatus::Fail, "{changes}: {check:?}");
            assert_eq!(
                check.fix(),
                Some(
                    r"In an administrator PowerShell, run `New-NetFirewallRule -DisplayName 'Mimux terminals' -Direction Inbound -Program 'C:\Users\someone\.cargo\bin\mimux-server.exe' -Protocol UDP -LocalPort 7681 -Action Allow -Profile Private`."
                ),
                "{changes}"
            );
        }
    }

    #[test]
    fn a_rule_for_only_some_of_the_networks_profiles_warns_naming_the_others() {
        let check = checked(
            &[network("Corp", "DomainAuthenticated"), private()],
            &[rule(&json!({"Profile": "Private"}))],
        );

        assert_eq!(check.status(), CheckStatus::Warn);
        assert!(
            check
                .detail()
                .contains("but not on the Domain network profile"),
            "{check:?}"
        );
        assert!(
            check.fix().unwrap().ends_with("-Profile Domain`."),
            "{check:?}"
        );
    }

    #[test]
    fn a_public_network_warns_suggesting_to_make_it_private_rather_than_open_the_port_there() {
        let wifi = network("Wi-Fi", "Public");

        let unopened = checked(std::slice::from_ref(&wifi), &[]);
        assert_eq!(unopened.status(), CheckStatus::Warn, "{unopened:?}");
        let fix = unopened.fix().unwrap();
        assert!(
            fix.contains(
                "`Set-NetConnectionProfile -InterfaceAlias 'Wi-Fi' -NetworkCategory Private`"
            ),
            "{fix}"
        );
        assert!(fix.contains("-Profile Private`."), "{fix}");

        let beside_a_private_one = checked(
            &[wifi.clone(), private()],
            &[rule(&json!({"Profile": "Private"}))],
        );
        assert_eq!(beside_a_private_one.status(), CheckStatus::Warn);
        assert!(
            !beside_a_private_one
                .fix()
                .unwrap()
                .contains("New-NetFirewallRule"),
            "{beside_a_private_one:?}"
        );

        let opened = checked(&[wifi.clone(), private()], &[rule(&json!({}))]);
        assert_eq!(opened.status(), CheckStatus::Pass, "{opened:?}");
        let blocked_there = checked(
            &[wifi, private()],
            &[
                rule(&json!({})),
                rule(&json!({"Action": "Block", "Profile": "Public"})),
            ],
        );
        assert_eq!(
            blocked_there.status(),
            CheckStatus::Warn,
            "{blocked_there:?}"
        );
    }

    #[test]
    fn a_firewall_off_for_the_networks_passes_and_unreadable_rules_warn() {
        let private_off = |networks: Value| {
            parse_firewall(
                &json!({
                    "Profiles": [
                        {"Name": "Domain", "Enabled": true},
                        {"Name": "Private", "Enabled": false},
                        {"Name": "Public", "Enabled": true}
                    ],
                    "Networks": networks,
                    "Rules": []
                })
                .to_string(),
            )
        };

        assert_eq!(
            windows_check(port(), Path::new(SERVER), private_off(json!([private()]))).status(),
            CheckStatus::Pass
        );
        assert_eq!(
            windows_check(port(), Path::new(SERVER), private_off(json!([]))).status(),
            CheckStatus::Fail
        );
        let unreadable = windows_check(port(), Path::new(SERVER), parse_firewall("not json"));
        assert_eq!(unreadable.status(), CheckStatus::Warn);
        assert!(
            unreadable
                .fix()
                .is_some_and(|fix| fix.contains("New-NetFirewallRule")),
            "{unreadable:?}"
        );
    }

    #[test]
    fn every_single_quote_powershell_reads_stays_inside_the_quoted_string() {
        assert_eq!(
            powershell_quoted(r"C:\o'neil ‘a’ ‚b‛"),
            r"'C:\o''neil ‘‘a’’ ‚‚b‛‛'"
        );
    }
}
