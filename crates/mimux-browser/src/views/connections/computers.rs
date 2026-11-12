//! Computers this installed client can switch between. The server that served the page is always
//! one of them; other computers join after pairing from this page.
//!
//! The computer chosen in Connections is the preferred one. When it does not answer, the app uses
//! another paired computer for the rest of the browsing session; see [`super::computer_failover`].

use std::{fmt, str::FromStr};

use mimux_client::MimuxClient;
use mimux_models::connections::{
    ConnectionOrigin, PAIRING_URL_FRAGMENT_PARAMETER, client_start::PageRestartReason,
};

use super::computer_failover::ComputerCandidates;
use crate::shared::{
    browser_storage::{BrowserStorageKey, local_storage},
    error::opaque_diagnostic,
};

const SAVED_COMPUTERS_STORAGE_KEY: BrowserStorageKey<SavedComputers> =
    BrowserStorageKey::new("mimux.computers");
const SELECTED_COMPUTER_STORAGE_KEY: BrowserStorageKey<SelectedComputer> =
    BrowserStorageKey::new("mimux.computer");
/// Session storage naming the computer used while the preferred one does not answer, so reloads
/// in the same app session keep it and reopening the app tries the preferred computer again.
const FALLBACK_COMPUTER_STORAGE_KEY: BrowserStorageKey<SelectedComputer> =
    BrowserStorageKey::new("mimux.computer.fallback");
const SAVED_COMPUTERS_MAX: usize = 8;

/// Computers paired from this page besides the page's own server, in the order they were added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SavedComputers(Vec<ConnectionOrigin>);

impl SavedComputers {
    pub(super) fn iter(&self) -> impl Iterator<Item = &ConnectionOrigin> {
        self.0.iter()
    }

    fn contains(&self, origin: &ConnectionOrigin) -> bool {
        self.0.contains(origin)
    }

    fn remove(&mut self, origin: &ConnectionOrigin) {
        self.0.retain(|saved| saved != origin);
    }

    /// Adds `origin` unless it is already saved, dropping the oldest computer at capacity.
    fn insert(&mut self, origin: ConnectionOrigin) {
        if self.contains(&origin) {
            return;
        }
        if self.0.len() == SAVED_COMPUTERS_MAX {
            self.0.remove(0);
        }
        self.0.push(origin);
    }
}

impl FromStr for SavedComputers {
    type Err = std::convert::Infallible;

    /// Repairs stored text by skipping invalid lines and duplicates.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let mut computers = Self::default();
        for origin in value
            .lines()
            .filter_map(|line| ConnectionOrigin::parse(line).ok())
        {
            computers.insert(origin);
        }
        Ok(computers)
    }
}

impl fmt::Display for SavedComputers {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, origin) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str("\n")?;
            }
            formatter.write_str(origin.as_str())?;
        }
        Ok(())
    }
}

struct SelectedComputer(ConnectionOrigin);

impl FromStr for SelectedComputer {
    type Err = mimux_models::connections::ConnectionValueError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        ConnectionOrigin::parse(value).map(Self)
    }
}

impl fmt::Display for SelectedComputer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0.as_str())
    }
}

/// The computer the application client calls, chosen once when the page loads.
#[derive(Clone, Debug)]
pub(crate) struct ComputerSelection {
    /// The server that served this page.
    pub(crate) page: ConnectionOrigin,
    /// The computer chosen in Connections, or the page's server.
    pub(crate) preferred: ConnectionOrigin,
    /// The computer this page calls: the preferred one unless it did not answer.
    pub(crate) selected: ConnectionOrigin,
    pub(super) saved: SavedComputers,
}

impl ComputerSelection {
    /// Reads the saved selection, falling back to the page's server, and starts on this session's
    /// fallback computer when one is still saved. A pairing link always targets the page's
    /// server, since its code was issued there.
    pub(crate) fn load(page: ConnectionOrigin) -> Self {
        let storage = local_storage();
        let saved = storage
            .as_ref()
            .map(read_saved_computers)
            .unwrap_or_default();
        let stored = storage
            .as_ref()
            .and_then(|storage| SELECTED_COMPUTER_STORAGE_KEY.read(storage).ok().flatten())
            .map(|selected| selected.0);
        let fallback = session_storage()
            .and_then(|storage| FALLBACK_COMPUTER_STORAGE_KEY.read(&storage).ok().flatten())
            .map(|selected| selected.0);
        let pairing_link = page_has_pairing_link();
        let preferred =
            select_computer(&saved, stored, pairing_link).unwrap_or_else(|| page.clone());
        let selected = select_fallback(&page, &saved, &preferred, fallback, pairing_link)
            .unwrap_or_else(|| preferred.clone());
        Self {
            page,
            preferred,
            selected,
            saved,
        }
    }

    pub(crate) fn is_page_computer(&self) -> bool {
        self.selected == self.page
    }

    /// The app calls another computer because the preferred one did not answer.
    pub(crate) fn is_fallback(&self) -> bool {
        self.selected != self.preferred
    }

    /// The app knows other computers it could call instead.
    pub(crate) fn has_alternatives(&self) -> bool {
        self.saved.iter().next().is_some()
    }

    /// Whether a launch checks which computer answers before calling one; a pairing link always
    /// pairs with the page's server.
    pub(crate) fn chooses_at_launch(&self) -> bool {
        self.has_alternatives() && !page_has_pairing_link()
    }

    /// Lists the page's server first, then the computers paired from this page.
    pub(super) fn computers(&self) -> impl Iterator<Item = &ConnectionOrigin> {
        std::iter::once(&self.page).chain(self.saved.iter())
    }

    /// Orders every known computer for a choice that starts from the selected one.
    pub(super) fn candidates(&self) -> ComputerCandidates {
        ComputerCandidates::new(&self.selected, &self.preferred, self.computers())
    }

    /// Calls `origin` for the rest of this page and app session.
    pub(super) fn use_computer(mut self, origin: &ConnectionOrigin) -> Self {
        self.selected = origin.clone();
        if let Some(storage) = session_storage() {
            let saved = if self.is_fallback() {
                FALLBACK_COMPUTER_STORAGE_KEY.write(&storage, &SelectedComputer(origin.clone()))
            } else {
                FALLBACK_COMPUTER_STORAGE_KEY.remove(&storage)
            };
            if let Err(error) = saved {
                crate::shared::error::log_error(
                    "saving the session's fallback computer failed",
                    ComputerChangeError::Storage(opaque_diagnostic(&error)),
                );
            }
        }
        self
    }

    /// Prefixes a server-relative `path` with the selected computer's origin.
    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{path}", self.selected.as_str())
    }
}

/// Chooses a saved computer, or `None` for the page's server.
fn select_computer(
    saved: &SavedComputers,
    stored: Option<ConnectionOrigin>,
    pairing_link: bool,
) -> Option<ConnectionOrigin> {
    stored.filter(|origin| !pairing_link && saved.contains(origin))
}

/// Keeps this session's fallback while it is still a known computer other than the preferred one.
fn select_fallback(
    page: &ConnectionOrigin,
    saved: &SavedComputers,
    preferred: &ConnectionOrigin,
    fallback: Option<ConnectionOrigin>,
    pairing_link: bool,
) -> Option<ConnectionOrigin> {
    fallback.filter(|origin| {
        !pairing_link && origin != preferred && (origin == page || saved.contains(origin))
    })
}

fn session_storage() -> Option<web_sys::Storage> {
    web_sys::window().and_then(|window| window.session_storage().ok().flatten())
}

fn page_has_pairing_link() -> bool {
    let fragment = web_sys::window()
        .and_then(|window| window.location().hash().ok())
        .unwrap_or_default();
    url::form_urlencoded::parse(fragment.trim_start_matches('#').as_bytes())
        .any(|(key, _)| key == "setup" || key == PAIRING_URL_FRAGMENT_PARAMETER)
}

fn read_saved_computers(storage: &web_sys::Storage) -> SavedComputers {
    SAVED_COMPUTERS_STORAGE_KEY
        .read(storage)
        .ok()
        .flatten()
        .unwrap_or_default()
}

#[derive(Clone, Copy)]
pub(super) enum ComputerChange<'a> {
    /// Makes `origin` the preferred computer.
    SwitchTo(&'a ConnectionOrigin),
    /// Uses `origin` for this app session because the selected computer stopped answering.
    FallBackTo(&'a ConnectionOrigin),
    Forget(&'a ConnectionOrigin),
}

#[derive(Debug, thiserror::Error)]
pub(super) enum ComputerChangeError {
    #[error("browser storage is unavailable")]
    StorageUnavailable,
    #[error("updating saved computers failed")]
    Storage(#[source] anyhow::Error),
    #[error("reloading the selected computer failed")]
    Navigation(#[source] anyhow::Error),
}

pub(super) fn change(
    selection: &ComputerSelection,
    change: ComputerChange<'_>,
) -> Result<(), ComputerChangeError> {
    let window = web_sys::window().ok_or(ComputerChangeError::StorageUnavailable)?;
    let storage = window
        .local_storage()
        .map_err(|error| ComputerChangeError::Storage(opaque_diagnostic(&error)))?
        .ok_or(ComputerChangeError::StorageUnavailable)?;
    let session = window
        .session_storage()
        .map_err(|error| ComputerChangeError::Storage(opaque_diagnostic(&error)))?
        .ok_or(ComputerChangeError::StorageUnavailable)?;
    save_change(&storage, &session, selection, change)
        .map_err(|error| ComputerChangeError::Storage(opaque_diagnostic(&error)))?;
    super::page_start::record_page_restart(match change {
        ComputerChange::SwitchTo(_) => PageRestartReason::ComputerSwitched,
        ComputerChange::FallBackTo(_) => PageRestartReason::ComputerFellBack,
        ComputerChange::Forget(_) => PageRestartReason::ComputerForgotten,
    });
    match change {
        ComputerChange::SwitchTo(_) | ComputerChange::FallBackTo(_) => {
            window.location().set_href("/")
        }
        ComputerChange::Forget(_) => window.location().reload(),
    }
    .map_err(|error| ComputerChangeError::Navigation(opaque_diagnostic(&error)))
}

fn save_change(
    storage: &web_sys::Storage,
    session: &web_sys::Storage,
    selection: &ComputerSelection,
    change: ComputerChange<'_>,
) -> Result<(), wasm_bindgen::JsValue> {
    let mut saved = SAVED_COMPUTERS_STORAGE_KEY
        .read(storage)?
        .unwrap_or_default();
    match change {
        ComputerChange::SwitchTo(origin) if *origin == selection.page => {
            SELECTED_COMPUTER_STORAGE_KEY.remove(storage)?;
            FALLBACK_COMPUTER_STORAGE_KEY.remove(session)?;
        }
        ComputerChange::SwitchTo(origin) => {
            saved.insert(origin.clone());
            SAVED_COMPUTERS_STORAGE_KEY.write(storage, &saved)?;
            SELECTED_COMPUTER_STORAGE_KEY.write(storage, &SelectedComputer(origin.clone()))?;
            FALLBACK_COMPUTER_STORAGE_KEY.remove(session)?;
        }
        ComputerChange::FallBackTo(origin) if *origin == selection.preferred => {
            FALLBACK_COMPUTER_STORAGE_KEY.remove(session)?;
        }
        ComputerChange::FallBackTo(origin) => {
            FALLBACK_COMPUTER_STORAGE_KEY.write(session, &SelectedComputer(origin.clone()))?;
        }
        ComputerChange::Forget(origin) => {
            saved.remove(origin);
            SAVED_COMPUTERS_STORAGE_KEY.write(storage, &saved)?;
            if selection.preferred == *origin {
                SELECTED_COMPUTER_STORAGE_KEY.remove(storage)?;
            }
            if selection.selected == *origin {
                FALLBACK_COMPUTER_STORAGE_KEY.remove(session)?;
            }
        }
    }
    Ok(())
}

/// Reads an address typed for another computer, assuming HTTPS when the scheme is omitted.
pub(super) fn parse_computer_address(input: &str) -> Option<ConnectionOrigin> {
    let input = input.trim();
    let url = if input.contains("://") {
        url::Url::parse(input)
    } else {
        url::Url::parse(&format!("https://{input}"))
    }
    .ok()?;
    ConnectionOrigin::parse(&url.origin().ascii_serialization()).ok()
}

/// Names a computer by the first label of its DNS name, or by its address.
pub(super) fn computer_name(origin: &ConnectionOrigin) -> &str {
    origin
        .domain()
        .and_then(|domain| domain.split('.').next())
        .unwrap_or_else(|| origin.authority())
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ComputerClientError {
    #[cfg(not(target_arch = "wasm32"))]
    #[error("the native gRPC channel could not be created")]
    NativeChannel(#[from] tonic::transport::Error),
}

/// Creates the application client for `origin`.
#[cfg_attr(
    target_arch = "wasm32",
    expect(
        clippy::unnecessary_wraps,
        reason = "only the native host channel can fail"
    )
)]
pub(crate) fn client_for(origin: &ConnectionOrigin) -> Result<MimuxClient, ComputerClientError> {
    #[cfg(target_arch = "wasm32")]
    {
        Ok(MimuxClient::connect_grpc_web(origin.as_str().to_owned()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Ok(MimuxClient::connect_lazy(origin.as_str().to_owned())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(value: &str) -> ConnectionOrigin {
        ConnectionOrigin::parse(value).unwrap()
    }

    #[test]
    fn saved_computers_repair_storage_and_keep_the_newest() {
        let stored = "https://a.example\nnot an origin\nhttps://a.example\nhttps://b.example";
        let mut saved = stored.parse::<SavedComputers>().unwrap();
        assert_eq!(saved.to_string(), "https://a.example\nhttps://b.example");
        for index in 0..SAVED_COMPUTERS_MAX {
            saved.insert(origin(&format!("https://c{index}.example")));
        }
        assert_eq!(saved.iter().count(), SAVED_COMPUTERS_MAX);
        assert_eq!(saved.iter().next(), Some(&origin("https://c0.example")));
        saved.remove(&origin("https://c0.example"));
        assert_eq!(saved.iter().next(), Some(&origin("https://c1.example")));
    }

    #[test]
    fn selection_requires_a_saved_computer_and_yields_to_pairing_links() {
        let laptop = origin("https://laptop.example");
        let saved = SavedComputers(vec![laptop.clone()]);
        assert_eq!(
            select_computer(&saved, Some(laptop.clone()), false),
            Some(laptop.clone())
        );
        assert_eq!(select_computer(&saved, Some(laptop), true), None);
        assert_eq!(
            select_computer(&saved, Some(origin("https://other.example")), false),
            None
        );
    }

    #[test]
    fn a_session_fallback_must_be_another_known_computer() {
        let page = origin("https://desktop.example");
        let laptop = origin("https://laptop.example");
        let saved = SavedComputers(vec![laptop.clone()]);
        assert_eq!(
            select_fallback(&page, &saved, &page, Some(laptop.clone()), false),
            Some(laptop.clone())
        );
        assert_eq!(
            select_fallback(&page, &saved, &laptop, Some(page.clone()), false),
            Some(page.clone())
        );
        for (preferred, fallback, pairing_link) in [
            (&page, Some(page.clone()), false),
            (&page, Some(origin("https://forgotten.example")), false),
            (&page, Some(laptop.clone()), true),
            (&page, None, false),
        ] {
            assert_eq!(
                select_fallback(&page, &saved, preferred, fallback, pairing_link),
                None
            );
        }
    }

    #[test]
    fn computer_addresses_default_to_https_and_drop_paths() {
        for (input, expected) in [
            ("laptop.tail1234.ts.net", "https://laptop.tail1234.ts.net"),
            (
                " https://laptop.tail1234.ts.net/settings/connections ",
                "https://laptop.tail1234.ts.net",
            ),
            ("http://127.0.0.1:7683", "http://127.0.0.1:7683"),
        ] {
            assert_eq!(
                parse_computer_address(input).map(|origin| origin.as_str().to_owned()),
                Some(expected.to_owned()),
                "{input}"
            );
        }
        for input in ["", "ftp://laptop.example", "https://"] {
            assert_eq!(parse_computer_address(input), None, "{input}");
        }
    }

    #[test]
    fn computers_are_named_by_host_label_or_address() {
        assert_eq!(
            computer_name(&origin("https://laptop.tail1234.ts.net")),
            "laptop"
        );
        assert_eq!(
            computer_name(&origin("http://127.0.0.1:7683")),
            "127.0.0.1:7683"
        );
    }
}
