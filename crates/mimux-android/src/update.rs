//! The app's update from a Mimux server: which build to offer, when to look for one, and the shell
//! that looks and installs on threads of its own through [`UpdatePorts`], which the process root
//! fills with Android's HTTP client and installer.
//!
//! The servers are the computer list's `page_origins`, each box's Tailscale HTTPS origin, where
//! the box's server answers with the newest build it holds.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use mimux_models::{
    android_app::{AndroidAbi, AndroidAppRelease, AndroidVersionCode, AndroidVersionName},
    connections::HttpsConnectionOrigin,
};
use mimux_wire::android_app::apk_path;

use crate::{
    boot_clock::BootInstant,
    screens::{AppWindow, UpdateState, UpdateView},
};

/// How long after one look for a newer build the next starts while the app is in front.
pub const UPDATE_CHECK_INTERVAL: Duration = Duration::from_hours(1);
/// How long after a look the app's coming to the front starts another.
pub const UPDATE_CHECK_RESUME_GAP: Duration = Duration::from_mins(10);
/// How long each server has to connect and to send each part of its answer.
pub const UPDATE_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The ABI this library was built for, which the APK it came in was built for too.
#[must_use]
pub const fn built_abi() -> Option<AndroidAbi> {
    if cfg!(target_arch = "arm") {
        Some(AndroidAbi::ArmeabiV7a)
    } else if cfg!(target_arch = "aarch64") {
        Some(AndroidAbi::Arm64V8a)
    } else if cfg!(target_arch = "x86") {
        Some(AndroidAbi::X86)
    } else if cfg!(target_arch = "x86_64") {
        Some(AndroidAbi::X86_64)
    } else {
        None
    }
}

/// The build this process runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InstalledBuild {
    pub version_code: AndroidVersionCode,
    pub abi: AndroidAbi,
}

/// A newer build a server offers, and where its APK for this phone is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateOffer {
    pub version_name: AndroidVersionName,
    pub version_code: AndroidVersionCode,
    pub apk_url: String,
}

impl InstalledBuild {
    /// The newest of the servers' builds that is newer than this one and has an APK for its ABI;
    /// of builds with the same version code, the first server's.
    #[must_use]
    pub fn newest_offer<'a>(
        self,
        releases: impl IntoIterator<Item = (&'a HttpsConnectionOrigin, &'a AndroidAppRelease)>,
    ) -> Option<UpdateOffer> {
        let mut newest: Option<(&HttpsConnectionOrigin, &AndroidAppRelease)> = None;
        for (origin, release) in releases {
            let newer = release.version_code() > self.version_code
                && release.apk(self.abi).is_some()
                && newest.is_none_or(|(_, newest)| release.version_code() > newest.version_code());
            if newer {
                newest = Some((origin, release));
            }
        }
        newest.map(|(origin, release)| UpdateOffer {
            version_name: release.version_name().clone(),
            version_code: release.version_code(),
            apk_url: format!(
                "{}{}",
                origin.as_str().trim_end_matches('/'),
                apk_path(release.version_code(), self.abi)
            ),
        })
    }
}

/// What the home screen says of updates.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum UpdateStatus {
    /// No server offers a newer build, or the app has not looked yet.
    #[default]
    Current,
    Available(UpdateOffer),
    /// The app downloads the build and hands it to Android's installer.
    Downloading(UpdateOffer),
    /// Android asks the user to confirm the install.
    Confirming(UpdateOffer),
    /// The user has not let the app install apps; the app opened that setting.
    NeedsPermission(UpdateOffer),
    /// The download or the install failed; the user can try again.
    Failed(UpdateOffer),
}

impl UpdateStatus {
    /// The status once a look found `offer`: an install under way goes on, and a refusal of the
    /// same build stays until the user tries again.
    #[must_use]
    pub fn after_check(self, offer: Option<UpdateOffer>) -> Self {
        match self {
            Self::Downloading(_) | Self::Confirming(_) => self,
            Self::NeedsPermission(ref held) | Self::Failed(ref held)
                if offer.as_ref() == Some(held) =>
            {
                self
            }
            Self::Current | Self::Available(_) | Self::NeedsPermission(_) | Self::Failed(_) => {
                offer.map_or(Self::Current, Self::Available)
            }
        }
    }

    /// The build a tap of Update installs, when the status offers one to install.
    #[must_use]
    pub const fn installable(&self) -> Option<&UpdateOffer> {
        match self {
            Self::Available(offer) | Self::NeedsPermission(offer) | Self::Failed(offer) => {
                Some(offer)
            }
            Self::Current | Self::Downloading(_) | Self::Confirming(_) => None,
        }
    }

    /// The status once Android's installer finished with `outcome`.
    #[must_use]
    pub fn after_install(self, outcome: InstallOutcome) -> Self {
        let (Self::Confirming(offer) | Self::Downloading(offer)) = self else {
            return self;
        };
        match outcome {
            InstallOutcome::Installed => Self::Current,
            InstallOutcome::Cancelled => Self::Available(offer),
            InstallOutcome::Failed => Self::Failed(offer),
        }
    }
}

impl UpdateStatus {
    /// Shows this status in the home screen's update notice.
    pub fn show(&self, window: &AppWindow) {
        window.set_update(self.view());
    }

    fn view(&self) -> UpdateView {
        let (state, offer) = match self {
            Self::Current => return UpdateView::default(),
            Self::Available(offer) => (UpdateState::Available, offer),
            Self::Downloading(offer) => (UpdateState::Downloading, offer),
            Self::Confirming(offer) => (UpdateState::Confirming, offer),
            Self::NeedsPermission(offer) => (UpdateState::NeedsPermission, offer),
            Self::Failed(offer) => (UpdateState::Failed, offer),
        };
        UpdateView {
            state,
            version: offer.version_name.as_str().into(),
        }
    }
}

/// When the next look for a newer build is due.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UpdateCheckSchedule {
    last_started: Option<BootInstant>,
    running: bool,
}

impl UpdateCheckSchedule {
    /// Whether a look starts `now`: the first one, one [`UPDATE_CHECK_INTERVAL`] after the last,
    /// or, as the app comes to the front, one [`UPDATE_CHECK_RESUME_GAP`] after it; never while one
    /// runs.
    #[must_use]
    pub fn due(&self, now: BootInstant, came_to_front: bool) -> bool {
        if self.running {
            return false;
        }
        self.last_started.is_none_or(|started| {
            let since = now.saturating_duration_since(started);
            since >= UPDATE_CHECK_INTERVAL || (came_to_front && since >= UPDATE_CHECK_RESUME_GAP)
        })
    }

    pub fn start(&mut self, now: BootInstant) {
        self.last_started = Some(now);
        self.running = true;
    }

    pub fn finish(&mut self) {
        self.running = false;
    }
}

/// How Android's installer finished with a build the app handed it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstallOutcome {
    Installed,
    Cancelled,
    Failed,
}

/// How a handed-over install goes on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstallStart {
    /// Android asks the user to confirm.
    Confirming,
    /// The user has not let the app install apps; the setting is open.
    NeedsPermission,
}

/// A failure the shell logs, from Android's HTTP client or installer.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct UpdatePortError(pub String);

/// What the update reaches outside the process through.
pub trait UpdatePorts: Send + Sync + 'static {
    /// The newest build the server at `origin` holds, or `None` when it holds none, within
    /// [`UPDATE_REQUEST_TIMEOUT`].
    fn fetch_release(
        &self,
        origin: &HttpsConnectionOrigin,
    ) -> Result<Option<AndroidAppRelease>, UpdatePortError>;

    /// Downloads the APK at `apk_url` and hands it to Android's installer.
    fn install(&self, apk_url: &str) -> Result<InstallStart, UpdatePortError>;
}

/// The update's shell, shared by the home screen and Android's report of an install.
pub struct AppUpdate<P> {
    shared: Arc<Shared<P>>,
}

impl<P> Clone for AppUpdate<P> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
        }
    }
}

struct Shared<P> {
    ports: P,
    installed: InstalledBuild,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    servers: Vec<HttpsConnectionOrigin>,
    schedule: UpdateCheckSchedule,
    status: UpdateStatus,
}

impl<P: UpdatePorts> AppUpdate<P> {
    pub fn new(ports: P, installed: InstalledBuild) -> Self {
        Self {
            shared: Arc::new(Shared {
                ports,
                installed,
                state: Mutex::default(),
            }),
        }
    }

    #[must_use]
    pub fn status(&self) -> UpdateStatus {
        self.shared.lock().status.clone()
    }

    /// Starts a look at `servers` on a thread of its own when one is due.
    pub fn check_if_due(
        &self,
        now: BootInstant,
        came_to_front: bool,
        servers: Vec<HttpsConnectionOrigin>,
    ) {
        {
            let mut state = self.shared.lock();
            if state.servers != servers {
                state.servers.clone_from(&servers);
                state.status = std::mem::take(&mut state.status).after_check(None);
                state.schedule.last_started = None;
            }
            if servers.is_empty() || !state.schedule.due(now, came_to_front) {
                return;
            }
            state.schedule.start(now);
        }
        let shared = self.shared.clone();
        thread::spawn(move || shared.check(&servers));
    }

    /// Starts installing the offered build on a thread of its own, when the status offers one.
    pub fn install(&self) {
        let offer = {
            let mut state = self.shared.lock();
            let Some(offer) = state.status.installable().cloned() else {
                return;
            };
            state.status = UpdateStatus::Downloading(offer.clone());
            offer
        };
        let shared = self.shared.clone();
        thread::spawn(move || shared.install(offer));
    }

    /// Takes Android's report of how its installer finished.
    pub fn install_finished(&self, outcome: InstallOutcome) {
        log::info!("the update's install finished: {outcome:?}");
        let mut state = self.shared.lock();
        state.status = std::mem::take(&mut state.status).after_install(outcome);
    }
}

impl<P: UpdatePorts> Shared<P> {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn check(&self, servers: &[HttpsConnectionOrigin]) {
        let mut releases = Vec::new();
        for origin in servers {
            match self.ports.fetch_release(origin) {
                Ok(Some(release)) => releases.push((origin, release)),
                Ok(None) => {}
                Err(error) => {
                    log::info!("no build from {}: {error}", origin.as_str());
                }
            }
        }
        let offer = self
            .installed
            .newest_offer(releases.iter().map(|(origin, release)| (*origin, release)));
        if let Some(offer) = &offer {
            log::info!(
                "{} offers {} (version code {})",
                offer.apk_url,
                offer.version_name,
                offer.version_code
            );
        }
        let mut state = self.lock();
        state.schedule.finish();
        if state.servers == servers {
            state.status = std::mem::take(&mut state.status).after_check(offer);
        }
    }

    fn install(&self, offer: UpdateOffer) {
        let status = match self.ports.install(&offer.apk_url) {
            Ok(InstallStart::Confirming) => UpdateStatus::Confirming(offer),
            Ok(InstallStart::NeedsPermission) => UpdateStatus::NeedsPermission(offer),
            Err(error) => {
                log::warn!("cannot install {}: {error}", offer.apk_url);
                UpdateStatus::Failed(offer)
            }
        };
        // Android can report a failed session before commit returns to this thread.
        let mut state = self.lock();
        if matches!(state.status, UpdateStatus::Downloading(_)) {
            state.status = status;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, time::Instant};

    use mimux_models::android_app::AndroidApkSize;

    use super::*;

    fn origin(host: &str) -> HttpsConnectionOrigin {
        HttpsConnectionOrigin::try_new(&format!("https://{host}")).unwrap()
    }

    fn code(value: u32) -> AndroidVersionCode {
        AndroidVersionCode::new(value).unwrap()
    }

    fn release(version_code: u32, abis: &[AndroidAbi]) -> AndroidAppRelease {
        AndroidAppRelease::new(
            AndroidVersionName::new(format!("0.1.0+{version_code}")).unwrap(),
            code(version_code),
            abis.iter()
                .map(|abi| (*abi, AndroidApkSize::new(1).unwrap()))
                .collect::<BTreeMap<_, _>>(),
        )
        .unwrap()
    }

    fn installed(version_code: u32) -> InstalledBuild {
        InstalledBuild {
            version_code: code(version_code),
            abi: AndroidAbi::ArmeabiV7a,
        }
    }

    fn offer(host: &str, version_code: u32) -> UpdateOffer {
        UpdateOffer {
            version_name: AndroidVersionName::new(format!("0.1.0+{version_code}")).unwrap(),
            version_code: code(version_code),
            apk_url: format!("https://{host}/android-app/releases/{version_code}/armeabi-v7a"),
        }
    }

    const ARM: &[AndroidAbi] = &[AndroidAbi::ArmeabiV7a];

    #[test]
    fn only_a_build_newer_than_the_installed_one_is_offered() {
        let tower = origin("tower.example.ts.net");
        for (published, offered) in [
            (9, None),
            (10, None),
            (11, Some(offer("tower.example.ts.net", 11))),
        ] {
            let release = release(published, ARM);

            assert_eq!(
                installed(10).newest_offer([(&tower, &release)]),
                offered,
                "{published}"
            );
        }
    }

    #[test]
    fn the_newest_build_among_the_servers_is_offered_the_first_server_winning_a_tie() {
        let (tower, laptop, desk) = (
            origin("tower.ts.net"),
            origin("laptop.ts.net"),
            origin("desk.ts.net"),
        );
        let (older, newer, newer_too) = (release(11, ARM), release(12, ARM), release(12, ARM));

        assert_eq!(
            installed(10).newest_offer([(&tower, &older), (&laptop, &newer), (&desk, &newer_too)]),
            Some(offer("laptop.ts.net", 12))
        );
    }

    #[test]
    fn a_build_without_this_phones_abi_is_not_offered() {
        let tower = origin("tower.ts.net");
        let laptop = origin("laptop.ts.net");
        let emulator_only = release(12, &[AndroidAbi::X86_64]);
        let phone = release(11, ARM);

        assert_eq!(installed(10).newest_offer([(&tower, &emulator_only)]), None);
        assert_eq!(
            installed(10).newest_offer([(&tower, &emulator_only), (&laptop, &phone)]),
            Some(offer("laptop.ts.net", 11))
        );
    }

    #[test]
    fn a_look_is_due_first_hourly_and_on_coming_to_the_front_after_a_pause() {
        let start = BootInstant::now();
        let mut schedule = UpdateCheckSchedule::default();
        assert!(schedule.due(start, false));

        schedule.start(start);
        assert!(
            !schedule.due(start + UPDATE_CHECK_INTERVAL, true),
            "one runs"
        );
        schedule.finish();
        assert!(!schedule.due(start + UPDATE_CHECK_RESUME_GAP, false));
        assert!(!schedule.due(start + Duration::from_secs(60), true));
        assert!(schedule.due(start + UPDATE_CHECK_RESUME_GAP, true));
        assert!(schedule.due(start + UPDATE_CHECK_INTERVAL, false));
    }

    #[test]
    fn a_look_leaves_an_install_under_way_and_a_refusal_of_the_same_build() {
        let (eleven, twelve) = (offer("t", 11), offer("t", 12));

        assert_eq!(
            UpdateStatus::Current.after_check(Some(eleven.clone())),
            UpdateStatus::Available(eleven.clone())
        );
        assert_eq!(
            UpdateStatus::Available(eleven.clone()).after_check(None),
            UpdateStatus::Current
        );
        for under_way in [
            UpdateStatus::Downloading(eleven.clone()),
            UpdateStatus::Confirming(eleven.clone()),
        ] {
            assert_eq!(
                under_way.clone().after_check(Some(twelve.clone())),
                under_way
            );
        }
        let failed = UpdateStatus::Failed(eleven.clone());
        assert_eq!(failed.clone().after_check(Some(eleven.clone())), failed);
        assert_eq!(
            failed.after_check(Some(twelve.clone())),
            UpdateStatus::Available(twelve)
        );
    }

    #[test]
    fn an_immediate_installer_failure_before_commit_returns_allows_retry() {
        let build = offer("tower", 11);
        let failed = UpdateStatus::Downloading(build.clone()).after_install(InstallOutcome::Failed);
        assert_eq!(failed.installable(), Some(&build));
    }

    #[test]
    fn a_cancelled_install_offers_the_build_again_and_a_failed_one_says_so() {
        let eleven = offer("t", 11);
        let confirming = UpdateStatus::Confirming(eleven.clone());

        assert_eq!(
            confirming.clone().after_install(InstallOutcome::Cancelled),
            UpdateStatus::Available(eleven.clone())
        );
        assert_eq!(
            confirming.clone().after_install(InstallOutcome::Failed),
            UpdateStatus::Failed(eleven)
        );
        assert_eq!(
            confirming.after_install(InstallOutcome::Installed),
            UpdateStatus::Current
        );
    }

    /// Servers that answer from a fixed table, and an installer that answers `start`.
    struct StandInPorts {
        releases: Vec<(HttpsConnectionOrigin, AndroidAppRelease)>,
        start: Result<InstallStart, ()>,
        installs: Mutex<Vec<String>>,
    }

    impl UpdatePorts for StandInPorts {
        fn fetch_release(
            &self,
            origin: &HttpsConnectionOrigin,
        ) -> Result<Option<AndroidAppRelease>, UpdatePortError> {
            if origin.as_str().contains("asleep") {
                return Err(UpdatePortError("connect timed out".to_owned()));
            }
            Ok(self
                .releases
                .iter()
                .find(|(held, _)| held == origin)
                .map(|(_, release)| release.clone()))
        }

        fn install(&self, apk_url: &str) -> Result<InstallStart, UpdatePortError> {
            self.installs.lock().unwrap().push(apk_url.to_owned());
            self.start
                .map_err(|()| UpdatePortError("the download broke off".to_owned()))
        }
    }

    fn update(start: Result<InstallStart, ()>) -> AppUpdate<StandInPorts> {
        AppUpdate::new(
            StandInPorts {
                releases: vec![(origin("tower.ts.net"), release(11, ARM))],
                start,
                installs: Mutex::default(),
            },
            installed(10),
        )
    }

    fn wait_for(
        update: &AppUpdate<StandInPorts>,
        accepts: impl Fn(&UpdateStatus) -> bool,
    ) -> UpdateStatus {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let status = update.status();
            if accepts(&status) || Instant::now() > deadline {
                return status;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn editing_trusted_servers_refreshes_offers_without_waiting_for_the_next_check() {
        let update = update(Ok(InstallStart::Confirming));
        let now = BootInstant::now();
        update.check_if_due(now, true, vec![origin("tower.ts.net")]);
        assert!(
            wait_for(&update, |status| status.installable().is_some())
                .installable()
                .is_some()
        );
        update.check_if_due(now, false, vec![]);
        assert_eq!(update.status(), UpdateStatus::Current);
    }

    #[test]
    fn a_look_past_a_sleeping_server_offers_the_build_and_a_tap_hands_it_to_android() {
        let update = update(Ok(InstallStart::Confirming));

        update.check_if_due(
            BootInstant::now(),
            true,
            vec![origin("asleep.ts.net"), origin("tower.ts.net")],
        );
        let tower_offer = offer("tower.ts.net", 11);
        assert_eq!(
            wait_for(&update, |status| *status != UpdateStatus::Current),
            UpdateStatus::Available(tower_offer.clone())
        );

        update.install();
        assert_eq!(
            wait_for(&update, |status| matches!(
                status,
                UpdateStatus::Confirming(_)
            )),
            UpdateStatus::Confirming(tower_offer.clone())
        );
        assert_eq!(
            update.shared.ports.installs.lock().unwrap().as_slice(),
            std::slice::from_ref(&tower_offer.apk_url)
        );
        update.install_finished(InstallOutcome::Cancelled);
        assert_eq!(update.status(), UpdateStatus::Available(tower_offer));
    }

    #[test]
    fn a_failed_download_lets_the_user_try_again() {
        let update = update(Err(()));
        update.check_if_due(BootInstant::now(), true, vec![origin("tower.ts.net")]);
        wait_for(&update, |status| *status != UpdateStatus::Current);

        update.install();

        assert_eq!(
            wait_for(&update, |status| matches!(status, UpdateStatus::Failed(_))),
            UpdateStatus::Failed(offer("tower.ts.net", 11))
        );
        assert!(update.status().installable().is_some());
    }
}
