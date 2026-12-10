//! A doctor report: each check's outcome, as text for a person or as versioned JSON.

use std::fmt::Write as _;

use serde::Serialize;

use crate::output::ExitCode;

const SCHEMA_VERSION: u8 = 1;
/// How far a check's detail and fix lines sit under its status.
const DETAIL_INDENT: &str = "      ";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CheckId {
    ServerExecutable,
    Configuration,
    MachineName,
    TerminalMultiplexer,
    Service,
    Server,
    WebtransportUdp,
    Firewall,
    Tailscale,
    ClaudeCodeHooks,
    CodexHooks,
    ClaudeCodeMcp,
    CodexMcp,
    PwfRelease,
    GtlRelease,
}

impl CheckId {
    const fn name(self) -> &'static str {
        match self {
            Self::ServerExecutable => "Server executable",
            Self::Configuration => "Configuration",
            Self::MachineName => "Machine name",
            Self::TerminalMultiplexer => "Terminal multiplexer",
            Self::Service => "User service",
            Self::Server => "Server",
            Self::WebtransportUdp => "WebTransport UDP port",
            Self::Firewall => "Firewall",
            Self::Tailscale => "Tailscale HTTPS and MagicDNS",
            Self::ClaudeCodeHooks => "Claude Code hooks",
            Self::CodexHooks => "Codex hooks",
            Self::ClaudeCodeMcp => "Claude Code MCP servers",
            Self::CodexMcp => "Codex MCP servers",
            Self::PwfRelease => "pwf release",
            Self::GtlRelease => "gtl release",
        }
    }
}

/// Only `Fail` makes `mimux doctor` exit non-zero; `Warn` marks what it cannot tell apart from a
/// working setup, and `Skip` what does not apply or waits on another check.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CheckStatus {
    Pass,
    Warn,
    Fail,
    Skip,
}

impl CheckStatus {
    const fn badge(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
            Self::Skip => "SKIP",
        }
    }
}

/// One check's outcome; a failure or a warning carries the fix to apply.
#[derive(Debug, Eq, PartialEq, Serialize)]
pub(super) struct Check {
    check: CheckId,
    status: CheckStatus,
    detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fix: Option<String>,
}

impl Check {
    pub(super) fn pass(check: CheckId, detail: impl Into<String>) -> Self {
        Self::new(check, CheckStatus::Pass, detail.into(), None)
    }

    pub(super) fn skip(check: CheckId, detail: impl Into<String>) -> Self {
        Self::new(check, CheckStatus::Skip, detail.into(), None)
    }

    pub(super) fn warn(check: CheckId, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self::new(check, CheckStatus::Warn, detail.into(), Some(fix.into()))
    }

    pub(super) fn fail(check: CheckId, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self::new(check, CheckStatus::Fail, detail.into(), Some(fix.into()))
    }

    const fn new(check: CheckId, status: CheckStatus, detail: String, fix: Option<String>) -> Self {
        Self {
            check,
            status,
            detail,
            fix,
        }
    }

    #[cfg(test)]
    pub(super) const fn status(&self) -> CheckStatus {
        self.status
    }

    #[cfg(test)]
    pub(super) fn detail(&self) -> &str {
        &self.detail
    }

    #[cfg(test)]
    pub(super) fn fix(&self) -> Option<&str> {
        self.fix.as_deref()
    }
}

#[derive(Debug, Serialize)]
pub(super) struct DoctorReport {
    schema_version: u8,
    checks: Vec<Check>,
}

impl DoctorReport {
    pub(super) const fn new(checks: Vec<Check>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            checks,
        }
    }

    fn failures(&self) -> usize {
        self.checks
            .iter()
            .filter(|check| check.status == CheckStatus::Fail)
            .count()
    }

    pub(super) fn exit_code(&self) -> ExitCode {
        if self.failures() == 0 {
            ExitCode::Success
        } else {
            ExitCode::CheckFailed
        }
    }

    pub(super) fn text(&self) -> String {
        let mut text = String::new();
        for check in &self.checks {
            text.push_str(check.status.badge());
            text.push_str("  ");
            text.push_str(check.check.name());
            text.push('\n');
            for line in check.detail.lines() {
                text.push_str(DETAIL_INDENT);
                text.push_str(line);
                text.push('\n');
            }
            if let Some(fix) = &check.fix {
                text.push_str(DETAIL_INDENT);
                text.push_str("Fix: ");
                text.push_str(fix);
                text.push('\n');
            }
        }
        text.push('\n');
        match self.failures() {
            0 => text.push_str("No check failed.\n"),
            1 => text.push_str("1 check failed.\n"),
            failures => {
                let _ = writeln!(text, "{failures} checks failed.");
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_puts_each_detail_and_fix_under_its_check_and_counts_the_failures() {
        let report = DoctorReport::new(vec![
            Check::pass(CheckId::Server, "healthy\non port 7681"),
            Check::fail(CheckId::MachineName, "missing", "Run `mimux setup`."),
            Check::skip(CheckId::CodexHooks, "Codex is not set up here."),
        ]);

        assert_eq!(
            report.text(),
            "PASS  Server\n      healthy\n      on port 7681\nFAIL  Machine name\n      missing\n      \
             Fix: Run `mimux setup`.\nSKIP  Codex hooks\n      Codex is not set up here.\n\n1 check \
             failed.\n"
        );
        assert_eq!(report.exit_code(), ExitCode::CheckFailed);
    }

    #[test]
    fn warnings_and_skips_pass_and_the_json_names_each_check() {
        let report = DoctorReport::new(vec![
            Check::warn(CheckId::Firewall, "ufw is on", "Allow UDP 7681."),
            Check::skip(CheckId::Tailscale, "not installed"),
        ]);

        assert_eq!(report.exit_code(), ExitCode::Success);
        assert!(report.text().ends_with("\nNo check failed.\n"));
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::json!({
                "schema_version": 1,
                "checks": [
                    {"check": "firewall", "status": "warn", "detail": "ufw is on", "fix": "Allow UDP 7681."},
                    {"check": "tailscale", "status": "skip", "detail": "not installed"},
                ]
            })
        );
    }
}
