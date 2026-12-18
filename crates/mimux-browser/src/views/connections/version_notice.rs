//! What the app says when the computer it calls was built from other protobuf definitions than
//! the app: both builds, which of them is newer, and what brings the older one up to date.

use mimux_models::connections::{
    ConnectionOrigin,
    build_identity::{BuildIdentity, BuildOrder},
};

/// The client's workspace version and recorded commit.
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
    /// The box that reported `computer`, which serves that build's client.
    pub(crate) computer_origin: ConnectionOrigin,
    pub(crate) remedy: VersionRemedy,
}

/// What brings the older side up to date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VersionRemedy {
    /// The computer is newer, so the app downloads the computer's version and reloads onto it.
    DownloadApp,
    /// The app is newer than the computer.
    UpdateComputer,
    /// Neither build says which is newer.
    UpdateBoth,
}

impl VersionRemedy {
    /// Whether the computer the app calls runs the newer build.
    pub(crate) const fn computer_is_newer(self) -> bool {
        matches!(self, Self::DownloadApp)
    }
}

impl VersionMismatch {
    /// Compares the app with the computer at `computer_origin` it calls, which reports no
    /// contract when it predates reporting one.
    pub(crate) fn detect(
        app_contract: &str,
        computer_contract: Option<&str>,
        app: Option<BuildIdentity>,
        computer: Option<BuildIdentity>,
        computer_origin: ConnectionOrigin,
    ) -> Option<Self> {
        if computer_contract == Some(app_contract) {
            return None;
        }
        let order = match (&computer, &app) {
            (Some(computer), Some(app)) => computer.order_against(app),
            _ => BuildOrder::Unordered,
        };
        let remedy = match order {
            BuildOrder::Newer => VersionRemedy::DownloadApp,
            BuildOrder::Older => VersionRemedy::UpdateComputer,
            BuildOrder::Unordered => VersionRemedy::UpdateBoth,
        };
        Some(Self {
            app,
            computer,
            computer_origin,
            remedy,
        })
    }

    /// The box whose client Update app downloads: the computer, while it runs the newer build,
    /// whichever box served the app.
    pub(crate) fn update_source(&self) -> Option<&ConnectionOrigin> {
        (self.remedy == VersionRemedy::DownloadApp).then_some(&self.computer_origin)
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::{ConnectionOrigin, build_identity::BuildIdentity};

    use super::{VersionMismatch, VersionRemedy};

    const OLDER: (&str, i64) = ("0123abcd", 1_795_000_000);
    const NEWER: (&str, i64) = ("4567cdef", 1_795_100_000);
    const COMPUTER: &str = "https://gus.example.ts.net";

    fn build((commit, committed_at): (&str, i64)) -> Option<BuildIdentity> {
        BuildIdentity::parse(commit, committed_at, Some("0.38.0")).ok()
    }

    fn computer() -> ConnectionOrigin {
        ConnectionOrigin::parse(COMPUTER).unwrap()
    }

    fn mismatch(
        app: Option<BuildIdentity>,
        computer_build: Option<BuildIdentity>,
    ) -> Option<VersionMismatch> {
        VersionMismatch::detect("old", Some("new"), app, computer_build, computer())
    }

    fn remedy(
        app: Option<BuildIdentity>,
        computer_build: Option<BuildIdentity>,
    ) -> Option<VersionRemedy> {
        mismatch(app, computer_build).map(|mismatch| mismatch.remedy)
    }

    #[test]
    fn a_matching_contract_shows_no_notice_whatever_the_builds() {
        assert_eq!(
            VersionMismatch::detect("same", Some("same"), build(OLDER), build(NEWER), computer()),
            None
        );
        assert_eq!(
            VersionMismatch::detect("same", Some("same"), None, None, computer()),
            None
        );
    }

    #[test]
    fn a_backdated_release_offers_an_app_update_and_never_a_downgrade() {
        let private = Some(BuildIdentity::parse(NEWER.0, NEWER.1, None).unwrap());
        assert_eq!(
            remedy(private.clone(), build(OLDER)),
            Some(VersionRemedy::DownloadApp)
        );
        assert_eq!(
            remedy(build(OLDER), private),
            Some(VersionRemedy::UpdateComputer)
        );
    }

    #[test]
    fn a_newer_computer_offers_its_own_client_as_the_update() {
        let newer = mismatch(build(OLDER), build(NEWER)).unwrap();

        assert_eq!(newer.remedy, VersionRemedy::DownloadApp);
        assert_eq!(newer.update_source(), Some(&computer()));
    }

    #[test]
    fn an_older_computer_is_the_one_to_update_and_offers_no_client() {
        let older = mismatch(build(NEWER), build(OLDER)).unwrap();

        assert_eq!(older.remedy, VersionRemedy::UpdateComputer);
        assert_eq!(older.update_source(), None);
    }

    #[test]
    fn a_missing_build_or_contract_leaves_the_order_unknown_and_offers_no_client() {
        assert_eq!(remedy(None, build(NEWER)), Some(VersionRemedy::UpdateBoth));
        assert_eq!(remedy(build(OLDER), None), Some(VersionRemedy::UpdateBoth));
        assert_eq!(
            remedy(build(OLDER), build(OLDER)),
            Some(VersionRemedy::UpdateBoth)
        );
        let predating =
            VersionMismatch::detect("contract", None, build(OLDER), None, computer()).unwrap();
        assert_eq!(predating.remedy, VersionRemedy::UpdateBoth);
        assert_eq!(predating.update_source(), None);
    }
}
