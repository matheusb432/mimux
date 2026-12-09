//! `mimux-server deliver`, which `mimux project deliver` runs once the project's build delivery
//! is on: it delivers this box's build of the checkout containing the working directory to the
//! configured remote hosts and reports each one.

use anyhow::Context as _;
use clap::Args;
use mimux_application::build_delivery::deliver_build::{
    self, BoxDeliveryOutcome, DeliverBuild, DeliveryEvent, InstallSite, TargetBuild,
};
use mimux_infra::build_delivery::{GitDeliverySource, SshDeliveryTargets};
use mimux_models::{
    RemoteHost,
    build_delivery::{ArtifactPath, DeliveryCheckout, InstallCommand},
};

use crate::config_file::ServerConfigPath;

/// The options of `mimux project deliver`, which passes them on unchanged.
#[derive(Args, Debug)]
pub struct DeliverArgs {
    #[arg(long)]
    force: bool,
    #[arg(long = "artifact", value_name = "PATH", value_parser = parse_artifact_path)]
    artifacts: Vec<ArtifactPath>,
    #[arg(long)]
    build_there: bool,
    #[arg(long)]
    dry_run: bool,
    #[arg(last = true, value_name = "COMMAND")]
    install_command: Vec<String>,
}

fn parse_artifact_path(value: &str) -> Result<ArtifactPath, String> {
    ArtifactPath::try_new(value).map_err(|error| error.to_string())
}

pub(crate) fn run(arguments: DeliverArgs) -> anyhow::Result<()> {
    let config_path = ServerConfigPath::from_environment(false)?;
    let this_box = crate::remote_hosts::configured_machine_name(&config_path)?;
    let hosts = mimux_infra::remote_hosts::read(config_path.as_path())?.hosts;
    let install_command = if arguments.install_command.is_empty() {
        InstallCommand::default()
    } else {
        InstallCommand::try_new(arguments.install_command)?
    };
    let request = DeliverBuild {
        this_box,
        hosts,
        directory: std::env::current_dir().context("reading the working directory")?,
        artifacts: arguments.artifacts,
        install_command,
        force: arguments.force,
        build_there: arguments.build_there,
        dry_run: arguments.dry_run,
    };
    let delivered = deliver_build::execute(
        &request,
        &GitDeliverySource,
        &SshDeliveryTargets,
        &mut |event| report(&event, &request.install_command),
    )?;
    if delivered.targets.is_empty() {
        println!(
            "no other box to deliver to: `remote.hosts` in {} lists none",
            config_path.as_path().display()
        );
    }
    if !delivered.failed.is_empty() {
        anyhow::bail!(
            "not delivered to: {}",
            delivered
                .failed
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    Ok(())
}

fn report(event: &DeliveryEvent<'_>, install_command: &InstallCommand) {
    match event {
        DeliveryEvent::Installing {
            host,
            source,
            site,
            build,
        } => {
            let action = match build {
                TargetBuild::Prebuilt => "sending this box's build and running",
                TargetBuild::Compile(_) => "building there with",
            };
            let head = &source.head;
            match site {
                InstallSite::Checkout { .. } => println!(
                    "{host}: fast-forwarding {} to {head}, {action} `{install_command}`",
                    source.root.display()
                ),
                InstallSite::Worktree(divergence) => println!(
                    "{host}: {divergence}; checking {head} out in a temporary worktree beside \
                     the checkout, {action} `{install_command}`"
                ),
            }
        }
        DeliveryEvent::Finished {
            host,
            source,
            outcome,
        } => match outcome {
            Ok(outcome) => report_outcome(host, source, outcome),
            Err(error) => eprintln!("Error: {host}: {error:#}"),
        },
    }
}

fn report_outcome(host: &RemoteHost, source: &DeliveryCheckout, outcome: &BoxDeliveryOutcome) {
    let head = &source.head;
    match outcome {
        BoxDeliveryOutcome::Installed { site, build } => {
            let place = match site {
                InstallSite::Checkout { previous_head } if previous_head != head => {
                    format!(" (fast-forwarded from {previous_head})")
                }
                InstallSite::Checkout { .. } => String::new(),
                InstallSite::Worktree(_) => " in a temporary worktree".to_owned(),
            };
            println!("{host}: installed {head}{}{place}", origin(build));
        }
        BoxDeliveryOutcome::WouldInstall { site, build } => {
            let place = match site {
                InstallSite::Checkout { previous_head } if previous_head != head => {
                    format!(" after fast-forwarding from {previous_head}")
                }
                InstallSite::Checkout { .. } => String::new(),
                InstallSite::Worktree(divergence) => {
                    format!(" in a temporary worktree, because {divergence}")
                }
            };
            let reason = match build {
                TargetBuild::Prebuilt => String::new(),
                TargetBuild::Compile(refusal) => format!("; {refusal}"),
            };
            println!(
                "{host}: would install {head}{}{place}{reason}",
                origin(build)
            );
        }
        BoxDeliveryOutcome::AlreadyInstalled => println!("{host}: already installed {head}"),
        BoxDeliveryOutcome::Kept(divergence) => println!(
            "{host}: kept its build because {divergence}; pass --force to install {head} there \
             from a temporary worktree"
        ),
        BoxDeliveryOutcome::NotCopied(refusal) => println!(
            "{host}: not updated, because {refusal}; pass --build-there to build {head} there"
        ),
        BoxDeliveryOutcome::MissingCheckout => {
            println!("{host}: no checkout at {}", source.root.display());
        }
        BoxDeliveryOutcome::Unreachable(error) => println!("{host}: not updated: {error}"),
    }
}

const fn origin(build: &TargetBuild) -> &'static str {
    match build {
        TargetBuild::Prebuilt => " from this box's build",
        TargetBuild::Compile(_) => ", built there",
    }
}
