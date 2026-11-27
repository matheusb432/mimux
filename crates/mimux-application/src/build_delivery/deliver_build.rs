//! Brings this box's commit of the checkout containing a directory to the same checkout on the
//! other boxes and installs this box's build of it there.
//!
//! Another box fetches this box's `HEAD`, fast-forwards its checkout, receives the artifacts at
//! the same paths, runs the install command with this box's build in place, and records the
//! installed commit. A box whose checkout or installed build has work this box lacks keeps its
//! build unless `force` installs this box's build there from a temporary worktree. A box that
//! cannot run the artifacts, or gets none, compiles the commit itself only with `build_there`.

use std::{fmt, path::PathBuf};

use mimux_models::{
    MachineName, RemoteHost,
    build_delivery::{
        ArtifactPath, ArtifactRequirements, CommitId, DeliveryCheckout, DeliveryPlan, Divergence,
        Incompatibility, InstallCommand, Machine, TargetContainment, incompatibilities,
        plan_delivery,
    },
};
use thiserror::Error;

use crate::ports::{
    DeliverySource, DeliveryTargetError, DeliveryTargets, InstallBuild, InstallError,
};

pub struct DeliverBuild {
    pub this_box: MachineName,
    /// The boxes to deliver to; this box among them is skipped.
    pub hosts: Vec<RemoteHost>,
    pub directory: PathBuf,
    /// Files this box's install command built from `HEAD`, relative to the checkout root.
    pub artifacts: Vec<ArtifactPath>,
    pub install_command: InstallCommand,
    pub force: bool,
    pub build_there: bool,
    pub dry_run: bool,
}

#[derive(Debug, Error)]
pub enum DeliverBuildError {
    #[error("{} is not inside a Git checkout", .0.display())]
    NotInCheckout(PathBuf),
    #[error("artifact {artifact} is not a file in {}", root.display())]
    ArtifactMissing {
        artifact: ArtifactPath,
        root: PathBuf,
    },
    #[error(transparent)]
    Source(#[from] anyhow::Error),
}

/// Why another box does not install this box's build.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CopyRefusal {
    NoArtifacts,
    /// This checkout's build may differ from its `HEAD`.
    SourceChanges,
    CannotRun(Vec<Incompatibility>),
}

impl fmt::Display for CopyRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoArtifacts => formatter.write_str("this delivery names no --artifact to send"),
            Self::SourceChanges => formatter.write_str(
                "this checkout has uncommitted changes, so its build may not match its last commit",
            ),
            Self::CannotRun(incompatibilities) => write!(
                formatter,
                "it cannot run this box's build: {}",
                incompatibilities
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        }
    }
}

/// Whether another box installs this box's build or compiles the commit there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TargetBuild {
    Prebuilt,
    /// `build_there` let the box compile, since it could not install this box's build.
    Compile(CopyRefusal),
}

impl TargetBuild {
    const fn install_build(&self) -> InstallBuild {
        match self {
            Self::Prebuilt => InstallBuild::Prebuilt,
            Self::Compile(_) => InstallBuild::Compile,
        }
    }
}

/// Where another box installs this box's commit from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InstallSite {
    /// Its checkout, fast-forwarded from the commit it had.
    Checkout { previous_head: CommitId },
    /// A temporary worktree, because its checkout diverged.
    Worktree(Divergence),
}

#[derive(Debug)]
pub enum BoxDeliveryOutcome {
    Installed {
        site: InstallSite,
        build: TargetBuild,
    },
    /// What a dry run found the box would do.
    WouldInstall {
        site: InstallSite,
        build: TargetBuild,
    },
    AlreadyInstalled,
    Kept(Divergence),
    NotCopied(CopyRefusal),
    MissingCheckout,
    Unreachable(DeliveryTargetError),
}

/// What the delivery reports while it runs, since each install's output streams in between.
pub enum DeliveryEvent<'event> {
    /// The box starts installing; the install command's output follows.
    Installing {
        host: &'event RemoteHost,
        source: &'event DeliveryCheckout,
        site: &'event InstallSite,
        build: &'event TargetBuild,
    },
    Finished {
        host: &'event RemoteHost,
        source: &'event DeliveryCheckout,
        outcome: &'event Result<BoxDeliveryOutcome, DeliveryTargetError>,
    },
}

/// The boxes the delivery tried and the ones it failed on.
#[derive(Debug, Default)]
pub struct DeliverBuildOk {
    pub targets: Vec<RemoteHost>,
    pub failed: Vec<RemoteHost>,
}

/// Delivers to each box in turn, reporting each through `report`.
///
/// # Errors
///
/// Fails before changing any box when the directory is outside a checkout, an artifact is
/// missing, or this box's checkout or build cannot be read.
pub fn execute(
    request: &DeliverBuild,
    source: &impl DeliverySource,
    targets: &impl DeliveryTargets,
    report: &mut impl FnMut(DeliveryEvent<'_>),
) -> Result<DeliverBuildOk, DeliverBuildError> {
    let this_host = request.this_box.as_remote_host();
    let mut hosts = Vec::new();
    for host in &request.hosts {
        if host != this_host && !hosts.contains(host) {
            hosts.push(host.clone());
        }
    }
    if hosts.is_empty() {
        return Ok(DeliverBuildOk::default());
    }
    let checkout = source
        .observe_checkout(&request.directory)?
        .ok_or_else(|| DeliverBuildError::NotInCheckout(request.directory.clone()))?;
    let artifact_files = request
        .artifacts
        .iter()
        .map(|artifact| checkout.root.join(artifact.as_path()))
        .collect::<Vec<_>>();
    if let Some((artifact, _)) = request
        .artifacts
        .iter()
        .zip(&artifact_files)
        .find(|(_, file)| !source.is_file(file))
    {
        return Err(DeliverBuildError::ArtifactMissing {
            artifact: artifact.clone(),
            root: checkout.root.clone(),
        });
    }
    let shipment = if request.artifacts.is_empty() {
        Err(CopyRefusal::NoArtifacts)
    } else if checkout.has_changes {
        Err(CopyRefusal::SourceChanges)
    } else {
        Ok(Shipment {
            requirements: source.read_requirements(&artifact_files)?,
            machine: source.observe_machine()?,
        })
    };
    let delivery = SourceDelivery {
        request,
        checkout,
        shipment,
        source,
        targets,
    };
    let mut failed = Vec::new();
    for host in &hosts {
        let outcome = delivery.deliver_to(host, report);
        let outcome = match outcome {
            Err(DeliveryTargetError::Unreachable { host, detail }) => Ok(
                BoxDeliveryOutcome::Unreachable(DeliveryTargetError::Unreachable { host, detail }),
            ),
            other => other,
        };
        if outcome.is_err() {
            failed.push(host.clone());
        }
        report(DeliveryEvent::Finished {
            host,
            source: &delivery.checkout,
            outcome: &outcome,
        });
    }
    Ok(DeliverBuildOk {
        targets: hosts,
        failed,
    })
}

/// This clean checkout's build of `HEAD`, which boxes that can run it install as it is.
struct Shipment {
    requirements: ArtifactRequirements,
    /// This box's kernel and architecture, which the build runs on.
    machine: Machine,
}

struct SourceDelivery<'request, Source, Targets> {
    request: &'request DeliverBuild,
    checkout: DeliveryCheckout,
    /// This box's build, or why it has none to send.
    shipment: Result<Shipment, CopyRefusal>,
    source: &'request Source,
    targets: &'request Targets,
}

impl<Source: DeliverySource, Targets: DeliveryTargets> SourceDelivery<'_, Source, Targets> {
    fn deliver_to(
        &self,
        host: &RemoteHost,
        report: &mut impl FnMut(DeliveryEvent<'_>),
    ) -> Result<BoxDeliveryOutcome, DeliveryTargetError> {
        let root = &self.checkout.root;
        let Some(target) = self.targets.observe_checkout(host, root)? else {
            return Ok(BoxDeliveryOutcome::MissingCheckout);
        };
        let containment = TargetContainment {
            head: self
                .source
                .containment(root, &target.head, &self.checkout.head)?,
            installed: target
                .installed
                .as_ref()
                .map(|installed| {
                    self.source
                        .containment(root, installed, &self.checkout.head)
                })
                .transpose()?,
        };
        let site = match plan_delivery(&self.checkout, &target, containment, self.request.force) {
            DeliveryPlan::AlreadyInstalled => return Ok(BoxDeliveryOutcome::AlreadyInstalled),
            DeliveryPlan::Keep(divergence) => return Ok(BoxDeliveryOutcome::Kept(divergence)),
            DeliveryPlan::FastForward => InstallSite::Checkout {
                previous_head: target.head,
            },
            DeliveryPlan::InstallInWorktree(divergence) => InstallSite::Worktree(divergence),
        };
        let build = match self.copy_refusal(host)? {
            None => TargetBuild::Prebuilt,
            Some(refusal) if self.request.build_there => TargetBuild::Compile(refusal),
            Some(refusal) => return Ok(BoxDeliveryOutcome::NotCopied(refusal)),
        };
        if self.request.dry_run {
            return Ok(BoxDeliveryOutcome::WouldInstall { site, build });
        }
        report(DeliveryEvent::Installing {
            host,
            source: &self.checkout,
            site: &site,
            build: &build,
        });
        self.targets.fetch(host, root, &self.request.this_box)?;
        match &site {
            InstallSite::Checkout { .. } => {
                self.targets.fast_forward(host, root, &self.checkout.head)?;
                self.install_in(host, root, &build)
                    .map_err(install_error_into_target_error)?;
            }
            InstallSite::Worktree(_) => {
                let worktree = self.targets.add_worktree(host, root, &self.checkout.head)?;
                let installed = match self.install_in(host, &worktree, &build) {
                    Err(InstallError::Abandoned(error)) => {
                        return Err(DeliveryTargetError::Failed(error.context(format!(
                            "kept the temporary worktree {} on {host}, since the install may \
                             still be running there",
                            worktree.display()
                        ))));
                    }
                    installed => installed.map_err(install_error_into_target_error),
                };
                let removed = self.targets.remove_worktree(host, root, &worktree);
                installed?;
                removed?;
            }
        }
        self.targets
            .record_installed(host, root, &self.checkout.head)?;
        Ok(BoxDeliveryOutcome::Installed { site, build })
    }

    /// Why `host` cannot install this box's build; `None` when it can.
    fn copy_refusal(&self, host: &RemoteHost) -> Result<Option<CopyRefusal>, DeliveryTargetError> {
        let shipment = match &self.shipment {
            Ok(shipment) => shipment,
            Err(refusal) => return Ok(Some(refusal.clone())),
        };
        let platform = self
            .targets
            .observe_platform(host, &shipment.requirements)?;
        let found = incompatibilities(&shipment.machine, &shipment.requirements, &platform);
        Ok((!found.is_empty()).then_some(CopyRefusal::CannotRun(found)))
    }

    fn install_in(
        &self,
        host: &RemoteHost,
        directory: &std::path::Path,
        build: &TargetBuild,
    ) -> Result<(), InstallError> {
        if *build == TargetBuild::Prebuilt {
            self.targets.send_artifacts(
                host,
                &self.checkout.root,
                &self.request.artifacts,
                directory,
            )?;
        }
        self.targets.install(
            host,
            directory,
            &self.request.install_command,
            build.install_build(),
            &self.request.this_box,
        )
    }
}

fn install_error_into_target_error(error: InstallError) -> DeliveryTargetError {
    match error {
        InstallError::Ended(error) => error,
        InstallError::Abandoned(error) => DeliveryTargetError::Failed(error),
    }
}
