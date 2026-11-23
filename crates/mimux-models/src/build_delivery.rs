//! Delivering this box's build of a checkout to the other boxes, which keep their checkouts at the
//! same paths: what another box does with this box's commit, and whether it runs this box's build.

mod artifact;
mod checkout;
mod compatibility;

pub use artifact::{ArtifactPath, ArtifactPathError, InstallCommand, InstallCommandError};
pub use checkout::{
    CheckoutBranch, CommitId, CommitIdError, Containment, DeliveryCheckout, DeliveryPlan,
    Divergence, TargetContainment, plan_delivery,
};
pub use compatibility::{
    ArtifactRequirements, BoxPlatform, Dependency, GLIBC_PRIVATE_VERSION, Incompatibility, Library,
    Machine, SymbolVersion, incompatibilities,
};

/// Names the box whose delivery runs the install command on another box, so that command
/// delivers to no other box.
pub const BUILD_DELIVERY_SOURCE_ENVIRONMENT_VARIABLE: &str = "MIMUX_BUILD_DELIVERY_SOURCE";
/// Set while the install command runs where this box's build is already in place, so it installs
/// those files without compiling.
pub const BUILD_DELIVERY_PREBUILT_ENVIRONMENT_VARIABLE: &str = "MIMUX_BUILD_DELIVERY_PREBUILT";
