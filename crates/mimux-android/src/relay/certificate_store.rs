//! The relay's certificates: each with its private key in one PEM file named by its validity, in a
//! directory of the app's internal storage, which no other app reads and a reinstall keeps; and the
//! set the relay holds in memory, minted and pruned as [the schedule](super::certificates) plans.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    io::Write as _,
    path::{Path, PathBuf},
    time::SystemTime,
};

use jiff::Timestamp;
use mimux_models::connections::wake_relay::{
    CertificateSha256, WakeRelayCertificate, WakeRelayCertificates,
};
use wtransport::{
    Identity,
    tls::{
        Certificate, CertificateChain, PrivateKey,
        rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject as _},
        self_signed::time::OffsetDateTime,
    },
};

use super::certificates::{self, CertificateWindow};

const FILE_EXTENSION: &str = "pem";
const TEMPORARY_EXTENSION: &str = "tmp";

/// The directory of certificate files.
struct CertificateStore {
    directory: PathBuf,
}

/// The certificates the relay holds, which its listener serves and its pages learn.
pub(super) struct RelayCertificates {
    store: CertificateStore,
    held: BTreeMap<CertificateWindow, Identity>,
    serving: Option<CertificateWindow>,
    /// Counts the changes to the held set, so a session tells when to list them again.
    revision: u64,
}

#[derive(Debug, thiserror::Error)]
enum MintCertificateError {
    #[error("its validity is outside the dates a certificate carries")]
    Validity,
    #[error(transparent)]
    Build(#[from] wtransport::tls::error::InvalidSan),
    #[error("cannot store it: {0}")]
    Store(#[source] io::Error),
}

#[derive(Debug, thiserror::Error)]
enum ReadCertificateError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("it holds no PEM certificate and PKCS #8 key")]
    Pem,
    #[error("its certificate is invalid: {0}")]
    Certificate(#[from] wtransport::tls::error::InvalidCertificate),
}

impl RelayCertificates {
    /// The certificates in `directory`, which it creates when missing, brought up to `now`.
    pub(super) fn open(directory: PathBuf, now: SystemTime) -> io::Result<Self> {
        fs::create_dir_all(&directory)?;
        let store = CertificateStore { directory };
        let held = store.load()?;
        let mut certificates = Self {
            store,
            held,
            serving: None,
            revision: 0,
        };
        certificates.refresh(now);
        Ok(certificates)
    }

    /// Mints and prunes as the schedule plans at `now`; says whether the certificate to serve
    /// changed to one the relay holds.
    pub(super) fn refresh(&mut self, now: SystemTime) -> bool {
        let plan = certificates::plan(now, &self.held.keys().copied().collect::<BTreeSet<_>>());
        let mut changed = false;
        for window in plan.prune {
            if let Err(error) = self.store.remove(window) {
                log::warn!("cannot delete the relay certificate {window:?}: {error}");
            }
            changed |= self.held.remove(&window).is_some();
        }
        let mut failures = Vec::new();
        for window in plan.mint {
            match self.store.mint(window) {
                Ok(identity) => {
                    self.held.insert(window, identity);
                    changed = true;
                }
                Err(error) => failures.push((window, error)),
            }
        }
        if let Some((window, error)) = failures.first() {
            log::warn!(
                "cannot mint {} relay certificates, among them {window:?}: {error}",
                failures.len()
            );
        }
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        let serving = self
            .held
            .contains_key(&plan.serve)
            .then_some(plan.serve)
            .or(self.serving);
        let serving_changed = serving != self.serving;
        self.serving = serving;
        serving_changed
    }

    /// The certificate to serve, while the relay holds one.
    pub(super) fn serving(&self) -> Option<Identity> {
        let window = self.serving?;
        self.held.get(&window).map(Identity::clone_identity)
    }

    /// The certificates the relay lists at `now`: those it holds that have not expired, as many as
    /// a listing holds, those valid now first.
    pub(super) fn published(&self, now: SystemTime) -> WakeRelayCertificates {
        let certificates = certificates::listed(
            now,
            self.held.keys().copied(),
            WakeRelayCertificates::COUNT_MAX,
        )
        .into_iter()
        .filter_map(|window| {
            let certificate = self
                .held
                .get(&window)?
                .certificate_chain()
                .as_slice()
                .first()?;
            let sha256 = CertificateSha256::new(*certificate.hash().as_ref());
            let not_before = Timestamp::from_second(window.not_before()).ok()?;
            let not_after = Timestamp::from_second(window.not_after()).ok()?;
            WakeRelayCertificate::try_new(sha256, not_before, not_after).ok()
        })
        .collect();
        WakeRelayCertificates::try_new(certificates).unwrap_or_default()
    }

    pub(super) const fn revision(&self) -> u64 {
        self.revision
    }
}

impl CertificateStore {
    /// Every certificate the directory holds. It deletes what an interrupted write left and files
    /// it cannot read, which the schedule mints again.
    fn load(&self) -> io::Result<BTreeMap<CertificateWindow, Identity>> {
        let mut held = BTreeMap::new();
        for entry in fs::read_dir(&self.directory)? {
            let path = entry?.path();
            if path
                .extension()
                .is_some_and(|extension| extension == TEMPORARY_EXTENSION)
            {
                remove_logged(&path);
                continue;
            }
            let Some(window) = window_of(&path) else {
                continue;
            };
            match read_identity(&path) {
                Ok(identity) => {
                    held.insert(window, identity);
                }
                Err(error) => {
                    log::warn!(
                        "deleting the unreadable relay certificate {}: {error}",
                        path.display()
                    );
                    remove_logged(&path);
                }
            }
        }
        Ok(held)
    }

    /// Makes the certificate for `window` and stores it, whole or not at all.
    fn mint(&self, window: CertificateWindow) -> Result<Identity, MintCertificateError> {
        let not_before = OffsetDateTime::from_unix_timestamp(window.not_before())
            .map_err(|_| MintCertificateError::Validity)?;
        let not_after = OffsetDateTime::from_unix_timestamp(window.not_after())
            .map_err(|_| MintCertificateError::Validity)?;
        let identity = Identity::self_signed_builder()
            .subject_alt_names(["localhost"])
            .validity_period(not_before, not_after)
            .build()?;
        self.save(window, &identity)
            .map_err(MintCertificateError::Store)?;
        Ok(identity)
    }

    fn save(&self, window: CertificateWindow, identity: &Identity) -> io::Result<()> {
        let path = self.path(window);
        let temporary = path.with_extension(TEMPORARY_EXTENSION);
        let mut text = String::new();
        for certificate in identity.certificate_chain().as_slice() {
            text.push_str(&certificate.to_pem());
        }
        text.push_str(&identity.private_key().to_secret_pem());
        let mut file = fs::File::create(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, &path)
    }

    fn remove(&self, window: CertificateWindow) -> io::Result<()> {
        match fs::remove_file(self.path(window)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn path(&self, window: CertificateWindow) -> PathBuf {
        self.directory.join(format!(
            "{}_{}.{FILE_EXTENSION}",
            window.not_before(),
            window.not_after()
        ))
    }
}

/// The window a certificate file's name gives: `<not before>_<not after>.pem` in Unix seconds.
fn window_of(path: &Path) -> Option<CertificateWindow> {
    if path.extension()? != FILE_EXTENSION {
        return None;
    }
    let (not_before, not_after) = path.file_stem()?.to_str()?.split_once('_')?;
    CertificateWindow::new(not_before.parse().ok()?, not_after.parse().ok()?)
}

fn read_identity(path: &Path) -> Result<Identity, ReadCertificateError> {
    let pem = fs::read(path)?;
    let certificate =
        CertificateDer::from_pem_slice(&pem).map_err(|_| ReadCertificateError::Pem)?;
    let PrivateKeyDer::Pkcs8(key) =
        PrivateKeyDer::from_pem_slice(&pem).map_err(|_| ReadCertificateError::Pem)?
    else {
        return Err(ReadCertificateError::Pem);
    };
    Ok(Identity::new(
        CertificateChain::single(Certificate::from_der(certificate.to_vec())?),
        PrivateKey::from_der_pkcs8(key.secret_pkcs8_der().to_vec()),
    ))
}

fn remove_logged(path: &Path) {
    if let Err(error) = fs::remove_file(path) {
        log::warn!("cannot delete {}: {error}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use mimux_models::connections::wake_relay::CertificateSha256;

    use super::RelayCertificates;

    const WEEK: Duration = Duration::from_hours(7 * 24);

    /// Thursday 2026-12-03T00:00:00Z, the start of a week since the Unix epoch.
    fn week_start() -> SystemTime {
        UNIX_EPOCH + Duration::from_hours(498_960)
    }

    fn serving_sha256(certificates: &RelayCertificates) -> CertificateSha256 {
        CertificateSha256::new(
            *certificates
                .serving()
                .unwrap()
                .certificate_chain()
                .as_slice()[0]
                .hash()
                .as_ref(),
        )
    }

    #[test]
    fn certificates_outlive_the_relay_and_an_interrupted_write_leaves_nothing_behind() {
        let directory = tempfile::tempdir().unwrap();
        let now = week_start();
        let first = RelayCertificates::open(directory.path().to_owned(), now).unwrap();
        let listed = first.published(now);
        let serving = serving_sha256(&first);
        drop(first);
        std::fs::write(directory.path().join("1_2.tmp"), "half a certificate").unwrap();
        std::fs::write(directory.path().join("3_4.pem"), "not a certificate").unwrap();

        let again = RelayCertificates::open(directory.path().to_owned(), now).unwrap();

        assert_eq!(again.published(now), listed);
        assert_eq!(serving_sha256(&again), serving);
        assert_eq!(again.revision(), 0, "nothing was minted again");
        assert!(!directory.path().join("1_2.tmp").exists());
        assert!(!directory.path().join("3_4.pem").exists());
        assert_eq!(listed.including_expired().len(), 54);
    }

    #[test]
    fn once_the_week_changes_the_relay_serves_the_certificate_it_listed_for_it() {
        let directory = tempfile::tempdir().unwrap();
        let mut certificates =
            RelayCertificates::open(directory.path().to_owned(), week_start()).unwrap();
        let listed = certificates.published(week_start());
        let next_week = week_start() + WEEK;
        let a_day_before_next_week =
            jiff::Timestamp::try_from(next_week - Duration::from_hours(24)).unwrap();
        let next_weeks = listed
            .including_expired()
            .iter()
            .find(|certificate| certificate.not_before() == a_day_before_next_week)
            .unwrap();

        assert!(certificates.refresh(next_week));

        assert_eq!(&serving_sha256(&certificates), next_weeks.sha256());
        assert!(!certificates.refresh(next_week + Duration::from_secs(3_600)));
    }

    #[test]
    fn a_clock_that_jumps_back_and_returns_leaves_the_certificates_pages_learned() {
        let directory = tempfile::tempdir().unwrap();
        let now = week_start();
        let mut certificates = RelayCertificates::open(directory.path().to_owned(), now).unwrap();
        let listed = certificates.published(now);

        certificates.refresh(now - 520 * WEEK);
        drop(certificates);
        let mut reopened =
            RelayCertificates::open(directory.path().to_owned(), now - 520 * WEEK).unwrap();
        reopened.refresh(now);

        assert_eq!(reopened.published(now), listed);
    }
}
