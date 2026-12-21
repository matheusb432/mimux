//! Whether Claude Code and Codex report their agents to mimux through its hooks, and reach the
//! mimux and pwf MCP servers, as `mimux agents install` registers them.

use super::report::{Check, CheckId};
use crate::{
    agents::install::{HooksRegistration, McpServersRegistration, RegistrationHome, Registrations},
    error::Error,
};

const INSTALL_FIX: &str = "Run `mimux agents install`, then restart running agent sessions.";

struct Harness {
    name: &'static str,
    hooks: CheckId,
    mcp_servers: CheckId,
}

const CLAUDE_CODE: Harness = Harness {
    name: "Claude Code",
    hooks: CheckId::ClaudeCodeHooks,
    mcp_servers: CheckId::ClaudeCodeMcp,
};

const CODEX: Harness = Harness {
    name: "Codex",
    hooks: CheckId::CodexHooks,
    mcp_servers: CheckId::CodexMcp,
};

pub(super) fn checks(registrations: Registrations) -> [Check; 4] {
    let [claude_hooks, claude_servers] = harness_checks(&CLAUDE_CODE, registrations.claude_code);
    let [codex_hooks, codex_servers] = harness_checks(&CODEX, registrations.codex);
    [claude_hooks, codex_hooks, claude_servers, codex_servers]
}

fn harness_checks(harness: &Harness, home: Result<RegistrationHome, Error>) -> [Check; 2] {
    match home {
        Ok(RegistrationHome::Present { hooks, mcp_servers }) => [
            hooks_check(harness, hooks),
            mcp_servers_check(harness, mcp_servers),
        ],
        Ok(RegistrationHome::Missing(home)) => {
            let detail = format!(
                "{} is not set up for this user: `{}` does not exist.",
                harness.name,
                home.display()
            );
            [
                Check::skip(harness.hooks, detail.clone()),
                Check::skip(harness.mcp_servers, detail),
            ]
        }
        Err(error) => [
            Check::skip(harness.hooks, error.to_string()),
            Check::skip(harness.mcp_servers, error.to_string()),
        ],
    }
}

fn hooks_check(harness: &Harness, hooks: Result<HooksRegistration, Error>) -> Check {
    let hooks = match hooks {
        Ok(hooks) => hooks,
        Err(error) => {
            return Check::fail(
                harness.hooks,
                error.to_string(),
                format!("Correct that file, then {}", lowercase_first(INSTALL_FIX)),
            );
        }
    };
    if let Some(switch) = hooks.turned_off_by {
        return Check::fail(
            harness.hooks,
            format!(
                "`{}` turns {}'s hooks off with `features.hooks = false`, so it reports no agent \
                 to mimux.",
                switch.display(),
                harness.name
            ),
            format!(
                "Remove `features.hooks = false` from `{}`.",
                switch.display()
            ),
        );
    }
    if hooks.missing_events.is_empty() {
        return Check::pass(
            harness.hooks,
            format!(
                "`{}` reports every agent event to mimux.",
                hooks.file.display()
            ),
        );
    }
    Check::fail(
        harness.hooks,
        format!(
            "`{}` does not report {} to mimux, so Mimux misses what its agents do.",
            hooks.file.display(),
            hooks.missing_events.join(", ")
        ),
        INSTALL_FIX,
    )
}

fn mcp_servers_check(harness: &Harness, servers: Result<McpServersRegistration, Error>) -> Check {
    let servers = match servers {
        Ok(servers) => servers,
        Err(error) => {
            return Check::fail(
                harness.mcp_servers,
                error.to_string(),
                format!("Correct that file, then {}", lowercase_first(INSTALL_FIX)),
            );
        }
    };
    if let Some(name) = servers.taken.first() {
        return Check::fail(
            harness.mcp_servers,
            format!(
                "`{}` has an MCP server named `{name}` that runs another command, so {} cannot \
                 reach Mimux's `{name}` server.",
                servers.file.display(),
                harness.name
            ),
            format!(
                "Rename or remove the `{name}` entry in `{}`, then {}",
                servers.file.display(),
                lowercase_first(INSTALL_FIX)
            ),
        );
    }
    if servers.missing.is_empty() {
        let file = servers.file.display();
        return Check::pass(
            harness.mcp_servers,
            if servers.not_installed.is_empty() {
                format!("`{file}` registers the mimux and pwf MCP servers.")
            } else {
                format!(
                    "`{file}` registers the mimux MCP server; {} is not installed.",
                    servers.not_installed.join(" and ")
                )
            },
        );
    }
    Check::fail(
        harness.mcp_servers,
        format!(
            "`{}` does not register the {} MCP {}.",
            servers.file.display(),
            servers
                .missing
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(" and "),
            if servers.missing.len() == 1 {
                "server"
            } else {
                "servers"
            }
        ),
        INSTALL_FIX,
    )
}

fn lowercase_first(sentence: &str) -> String {
    let mut characters = sentence.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(characters).collect()
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::doctor::report::CheckStatus;

    fn hooks(missing: &[&str], turned_off_by: Option<&str>) -> HooksRegistration {
        HooksRegistration {
            file: PathBuf::from("/home/someone/.codex/hooks.json"),
            missing_events: missing.iter().map(|&event| event.to_owned()).collect(),
            turned_off_by: turned_off_by.map(PathBuf::from),
        }
    }

    fn servers(missing: &[&str], taken: &[&'static str]) -> McpServersRegistration {
        McpServersRegistration {
            file: PathBuf::from("/home/someone/.codex/config.toml"),
            missing: missing.iter().map(|&name| name.to_owned()).collect(),
            taken: taken.to_vec(),
            not_installed: Vec::new(),
        }
    }

    #[test]
    fn missing_hooks_or_servers_fail_with_the_install_command() {
        let check = hooks_check(&CODEX, Ok(hooks(&["Stop", "SessionEnd"], None)));
        assert_eq!(check.status(), CheckStatus::Fail);
        assert!(check.detail().contains("Stop, SessionEnd"), "{check:?}");
        assert_eq!(check.fix(), Some(INSTALL_FIX));
        let check = mcp_servers_check(&CODEX, Ok(servers(&["pwf"], &[])));
        assert_eq!(check.status(), CheckStatus::Fail);
        assert!(check.detail().contains("`pwf` MCP server."), "{check:?}");
        assert_eq!(
            hooks_check(&CODEX, Ok(hooks(&[], None))).status(),
            CheckStatus::Pass
        );
        assert_eq!(
            mcp_servers_check(&CODEX, Ok(servers(&[], &[]))).status(),
            CheckStatus::Pass
        );
    }

    #[test]
    fn hooks_turned_off_or_a_name_another_server_holds_fail_with_their_own_fix() {
        let off = hooks_check(
            &CODEX,
            Ok(hooks(&[], Some("/home/someone/.codex/config.toml"))),
        );
        assert_eq!(off.status(), CheckStatus::Fail);
        assert!(
            off.fix()
                .unwrap()
                .starts_with("Remove `features.hooks = false`")
        );
        let taken = mcp_servers_check(&CODEX, Ok(servers(&[], &["pwf"])));
        assert_eq!(taken.status(), CheckStatus::Fail);
        assert!(
            taken
                .fix()
                .unwrap()
                .starts_with("Rename or remove the `pwf` entry")
        );
    }

    #[test]
    fn a_harness_without_a_home_skips_both_checks() {
        let [hooks, servers] = harness_checks(
            &CLAUDE_CODE,
            Ok(RegistrationHome::Missing(PathBuf::from(
                "/home/someone/.claude",
            ))),
        );

        assert_eq!(hooks.status(), CheckStatus::Skip);
        assert_eq!(servers.status(), CheckStatus::Skip);
    }
}
