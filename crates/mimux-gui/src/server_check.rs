use std::time::Duration;

use anyhow::Context as _;
use mimux_client::{MimuxClient, local_server, request};
use mimux_models::{
    TerminalMultiplexer, TerminalShellLifecycle, connections::ConfiguredServerPort,
};
use mimux_wire::pb;

use crate::server_start;

const CHECK_DURATION_MAX: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Setup {
    ChooseLifecycle,
    Restart(TerminalMultiplexer),
    Profile,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Action {
    Check,
    Use(TerminalMultiplexer),
    Restart(TerminalMultiplexer),
    CreateProfile,
}

fn next_step(
    active: TerminalShellLifecycle,
    configured: TerminalShellLifecycle,
    has_profile: bool,
) -> Option<Setup> {
    if active == TerminalShellLifecycle::Shell {
        return Some(
            configured
                .multiplexer()
                .map_or(Setup::ChooseLifecycle, Setup::Restart),
        );
    }
    (!has_profile).then_some(Setup::Profile)
}

/// Re-read before acting, since another window may have completed this step in the meantime.
/// A retry checks the result without repeating a write or a service restart.
pub(crate) fn check(
    port: ConfiguredServerPort,
    profile: Option<&str>,
    action: Action,
) -> anyhow::Result<Option<Setup>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("starting the connection runtime")?;
    let run = async {
        let client = connect(port).await?;
        let step = requirements(&client, port, profile).await?;
        match (step, action) {
            (Some(Setup::ChooseLifecycle), Action::Use(mux)) => {
                require_program(mux)?;
                let lifecycle = TerminalShellLifecycle::Multiplexer(mux);
                client
                    .system_settings()
                    .set_terminal_shell_lifecycle(request(pb::SetTerminalShellLifecycleRequest {
                        terminal_shell_lifecycle: i32::from(pb::TerminalShellLifecycle::from(
                            lifecycle,
                        )),
                    }))
                    .await
                    .context("saving the terminal lifecycle")?;
            }
            (Some(Setup::Profile), Action::CreateProfile) => {
                client
                    .ensure_active_profile()
                    .await
                    .context("setting up the first profile")?;
            }
            (Some(Setup::Restart(saved)), Action::Restart(confirmed)) if saved == confirmed => {
                require_program(saved)?;
                server_start::restart_service(port).await?;
                let restarted = connect(port).await?;
                return requirements(&restarted, port, profile).await;
            }
            _ => return Ok(step),
        }
        requirements(&client, port, profile).await
    };
    runtime
        .block_on(async { tokio::time::timeout(CHECK_DURATION_MAX, run).await })
        .with_context(|| {
            format!(
                "the Mimux server on port {port} did not answer within {} seconds",
                CHECK_DURATION_MAX.as_secs()
            )
        })?
}

fn require_program(mux: TerminalMultiplexer) -> anyhow::Result<()> {
    let program = match mux {
        TerminalMultiplexer::Tmux => "tmux",
        TerminalMultiplexer::HerdrCore => "hc",
    };
    anyhow::ensure!(
        gtk4::glib::find_program_in_path(program).is_some(),
        "Install {} so Mimux can find `{program}` on PATH, then try again.",
        mux.as_str()
    );
    Ok(())
}

async fn connect(port: ConfiguredServerPort) -> anyhow::Result<MimuxClient> {
    local_server::connect(port).await.map_err(|error| {
        let context = if matches!(error, local_server::LocalServerError::Unreachable(_)) {
            format!(
                "no Mimux server answers on port {port}; start it with `mimux up` or pass the port of a running one with `--port`"
            )
        } else {
            format!("reaching the Mimux server on port {port}")
        };
        anyhow::Error::new(error).context(context)
    })
}

async fn requirements(
    client: &MimuxClient,
    port: ConfiguredServerPort,
    profile: Option<&str>,
) -> anyhow::Result<Option<Setup>> {
    let has_profile = match profile {
        Some(profile) => {
            anyhow::ensure!(
                client.list_profiles().await?.iter().any(|candidate| {
                    candidate.name().as_str() == profile || candidate.id().to_string() == profile
                }),
                "the Mimux server on port {port} has no profile named `{profile}`"
            );
            true
        }
        None => client.active_profile().await?.is_some(),
    };
    let settings = client
        .system_settings()
        .get_system_settings(request(pb::GetSystemSettingsRequest {}))
        .await?
        .into_inner()
        .settings
        .context("server omitted terminal settings")?;
    Ok(next_step(
        mimux_wire::decode_terminal_shell_lifecycle(settings.active_terminal_shell_lifecycle)?,
        mimux_wire::decode_terminal_shell_lifecycle(settings.configured_terminal_shell_lifecycle)?,
        has_profile,
    ))
}

#[cfg(test)]
mod tests {
    use TerminalMultiplexer::{HerdrCore, Tmux};
    use TerminalShellLifecycle::{Multiplexer, Shell};

    use super::*;

    #[test]
    fn direct_shells_need_a_choice_then_a_restart_even_with_a_profile() {
        for has_profile in [true, false] {
            assert_eq!(
                next_step(Shell, Shell, has_profile),
                Some(Setup::ChooseLifecycle)
            );
            for mux in [Tmux, HerdrCore] {
                assert_eq!(
                    next_step(Shell, Multiplexer(mux), has_profile),
                    Some(Setup::Restart(mux))
                );
            }
        }
    }

    #[test]
    fn the_running_lifecycle_determines_whether_the_window_can_open() {
        for mux in [Tmux, HerdrCore] {
            let persistent = Multiplexer(mux);
            assert_eq!(
                next_step(persistent, persistent, false),
                Some(Setup::Profile)
            );
            assert_eq!(next_step(persistent, persistent, true), None);
            assert_eq!(next_step(persistent, Shell, true), None);
        }
    }
}
