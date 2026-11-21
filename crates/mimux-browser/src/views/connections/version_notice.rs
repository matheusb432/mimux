//! What the app says when the computer it calls was built from other protobuf definitions than
//! the app: both builds, which of them is newer, and what brings the older one up to date.

use mimux_models::connections::build_identity::{BuildIdentity, BuildOrder};

/// The commit this client was built from, which an install build records.
pub(crate) fn app_build() -> Option<BuildIdentity> {
    BuildIdentity::from_build_environment(
        option_env!("MIMUX_BUILD_COMMIT"),
        option_env!("MIMUX_BUILD_COMMITTED_AT_UNIX_SECONDS"),
    )
}

/// The app and the computer it calls speak different wire contracts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VersionMismatch {
    pub(crate) app: Option<BuildIdentity>,
    pub(crate) computer: Option<BuildIdentity>,
    pub(crate) remedy: VersionRemedy,
}

/// What brings the older side up to date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VersionRemedy {
    /// The computer is newer and served the app, so a reload starts the computer's version.
    ReloadApp,
    /// The computer is newer, but the app comes from another computer, which has to serve the
    /// new version before the app can start it.
    UpdateAppSource,
    /// The app is newer than the computer.
    UpdateComputer,
    /// Neither build says which is newer.
    UpdateBoth,
}

impl VersionRemedy {
    /// Whether the computer the app calls runs the newer build.
    pub(crate) const fn computer_is_newer(self) -> bool {
        matches!(self, Self::ReloadApp | Self::UpdateAppSource)
    }
}

impl VersionMismatch {
    /// Compares the app with the computer it calls, which reports no contract when it predates
    /// reporting one.
    pub(crate) fn detect(
        app_contract: &str,
        computer_contract: Option<&str>,
        app: Option<BuildIdentity>,
        computer: Option<BuildIdentity>,
        computer_served_app: bool,
    ) -> Option<Self> {
        if computer_contract == Some(app_contract) {
            return None;
        }
        let order = match (&computer, &app) {
            (Some(computer), Some(app)) => computer.order_against(app),
            _ => BuildOrder::Unordered,
        };
        let remedy = match order {
            BuildOrder::Newer if computer_served_app => VersionRemedy::ReloadApp,
            BuildOrder::Newer => VersionRemedy::UpdateAppSource,
            BuildOrder::Older => VersionRemedy::UpdateComputer,
            BuildOrder::Unordered => VersionRemedy::UpdateBoth,
        };
        Some(Self {
            app,
            computer,
            remedy,
        })
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::build_identity::BuildIdentity;

    use super::{VersionMismatch, VersionRemedy};

    const OLDER: (&str, i64) = ("7bdf1ff8", 1_795_000_000);
    const NEWER: (&str, i64) = ("582a071f", 1_795_100_000);

    fn build((commit, committed_at): (&str, i64)) -> Option<BuildIdentity> {
        BuildIdentity::parse(commit, committed_at).ok()
    }

    fn remedy(
        app: Option<BuildIdentity>,
        computer: Option<BuildIdentity>,
        computer_served_app: bool,
    ) -> Option<VersionRemedy> {
        VersionMismatch::detect("old", Some("new"), app, computer, computer_served_app)
            .map(|mismatch| mismatch.remedy)
    }

    #[test]
    fn a_matching_contract_shows_no_notice_whatever_the_builds() {
        assert_eq!(
            VersionMismatch::detect("same", Some("same"), build(OLDER), build(NEWER), true),
            None
        );
        assert_eq!(
            VersionMismatch::detect("same", Some("same"), None, None, false),
            None
        );
    }

    #[test]
    fn a_newer_computer_that_served_the_app_offers_a_reload() {
        assert_eq!(
            remedy(build(OLDER), build(NEWER), true),
            Some(VersionRemedy::ReloadApp)
        );
    }

    #[test]
    fn a_newer_computer_that_did_not_serve_the_app_points_at_the_one_that_did() {
        assert_eq!(
            remedy(build(OLDER), build(NEWER), false),
            Some(VersionRemedy::UpdateAppSource)
        );
    }

    #[test]
    fn an_older_computer_is_the_one_to_update() {
        for computer_served_app in [true, false] {
            assert_eq!(
                remedy(build(NEWER), build(OLDER), computer_served_app),
                Some(VersionRemedy::UpdateComputer)
            );
        }
    }

    #[test]
    fn a_missing_build_or_contract_leaves_the_order_unknown() {
        assert_eq!(
            remedy(None, build(NEWER), true),
            Some(VersionRemedy::UpdateBoth)
        );
        assert_eq!(
            remedy(build(OLDER), None, true),
            Some(VersionRemedy::UpdateBoth)
        );
        assert_eq!(
            remedy(build(OLDER), build(OLDER), true),
            Some(VersionRemedy::UpdateBoth)
        );
        let predating = VersionMismatch::detect("contract", None, build(OLDER), None, true);
        assert_eq!(
            predating.map(|mismatch| mismatch.remedy),
            Some(VersionRemedy::UpdateBoth)
        );
    }
}
