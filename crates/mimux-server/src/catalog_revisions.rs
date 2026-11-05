//! Revisions of the catalogs clients cache, so a returning client reloads only those that moved.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mimux_wire::pb;

/// Covers the time a request spends between the client measuring how long it held its catalogs
/// and the server comparing that with its own changes.
const HELD_FOR_MARGIN: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Catalog {
    /// Profile membership, settings, or the shared active profile.
    Profiles,
    Projects,
    /// Terminal actions, layouts, keybars, command menus, or controls.
    TerminalConfiguration,
}

const CATALOGS: [Catalog; 3] = [
    Catalog::Profiles,
    Catalog::Projects,
    Catalog::TerminalConfiguration,
];

impl Catalog {
    const fn index(self) -> usize {
        match self {
            Self::Profiles => 0,
            Self::Projects => 1,
            Self::TerminalConfiguration => 2,
        }
    }
}

/// Each catalog's revision within one server process, which `epoch` identifies.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CatalogRevisions {
    epoch: u64,
    revisions: [u64; 3],
}

impl From<CatalogRevisions> for pb::CatalogRevisions {
    fn from(value: CatalogRevisions) -> Self {
        let [profiles, projects, terminal_configuration] = value.revisions;
        Self {
            epoch: value.epoch,
            profiles,
            projects,
            terminal_configuration,
        }
    }
}

impl From<pb::CatalogRevisions> for CatalogRevisions {
    fn from(value: pb::CatalogRevisions) -> Self {
        Self {
            epoch: value.epoch,
            revisions: [value.profiles, value.projects, value.terminal_configuration],
        }
    }
}

/// What a client says it holds when it opens the stream.
#[derive(Clone, Copy, Debug)]
pub(crate) enum HeldCatalogs {
    /// It says nothing, as clients that predate revisions do.
    Unknown,
    Revisions(CatalogRevisions),
    /// It read its catalogs within this time and has no revisions yet.
    HeldFor(Duration),
}

impl From<&pb::WatchCatalogChangesRequest> for HeldCatalogs {
    fn from(request: &pb::WatchCatalogChangesRequest) -> Self {
        match (request.known, request.held_for_ms) {
            (Some(known), _) => Self::Revisions(known.into()),
            (None, Some(held_for_ms)) => Self::HeldFor(Duration::from_millis(held_for_ms)),
            (None, None) => Self::Unknown,
        }
    }
}

/// The catalogs a response names.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct NamedCatalogs([bool; 3]);

impl NamedCatalogs {
    const EVERY: Self = Self([true; 3]);

    fn names(self, catalog: Catalog) -> bool {
        self.0[catalog.index()]
    }

    pub(crate) fn is_empty(self) -> bool {
        self == Self::default()
    }

    pub(crate) fn response(self, revisions: CatalogRevisions) -> pb::WatchCatalogChangesResponse {
        pb::WatchCatalogChangesResponse {
            profiles: self.names(Catalog::Profiles),
            projects: self.names(Catalog::Projects),
            terminal_configuration: self.names(Catalog::TerminalConfiguration),
            revisions: Some(revisions.into()),
        }
    }
}

/// Each catalog's revision and latest change in this server process.
#[derive(Debug)]
pub(crate) struct CatalogLedger {
    started_at: Instant,
    revisions: CatalogRevisions,
    changed_at: [Option<Instant>; 3],
}

impl CatalogLedger {
    pub(crate) fn new(epoch: u64, started_at: Instant) -> Self {
        Self {
            started_at,
            revisions: CatalogRevisions {
                epoch,
                revisions: [0; 3],
            },
            changed_at: [None; 3],
        }
    }

    /// Starts a ledger whose epoch differs from earlier processes'.
    pub(crate) fn start() -> Self {
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX)
            });
        Self::new(epoch, Instant::now())
    }

    pub(crate) fn record(&mut self, catalog: Catalog, at: Instant) {
        let revision = &mut self.revisions.revisions[catalog.index()];
        *revision = revision.wrapping_add(1);
        self.changed_at[catalog.index()] = Some(at);
    }

    pub(crate) const fn revisions(&self) -> CatalogRevisions {
        self.revisions
    }

    fn changed_within(&self, catalog: Catalog, window: Duration, now: Instant) -> bool {
        self.changed_at[catalog.index()]
            .is_some_and(|changed_at| now.saturating_duration_since(changed_at) < window)
    }

    /// The catalogs a client holding `held` reloads at `now`.
    pub(crate) fn changed_since(&self, held: HeldCatalogs, now: Instant) -> NamedCatalogs {
        match held {
            HeldCatalogs::Unknown => NamedCatalogs::EVERY,
            HeldCatalogs::Revisions(known) if known.epoch != self.revisions.epoch => {
                NamedCatalogs::EVERY
            }
            HeldCatalogs::Revisions(known) => NamedCatalogs(CATALOGS.map(|catalog| {
                known.revisions[catalog.index()] != self.revisions.revisions[catalog.index()]
            })),
            HeldCatalogs::HeldFor(held_for) => {
                let window = held_for.saturating_add(HELD_FOR_MARGIN);
                // Another process may have changed any catalog before this one started.
                if now.saturating_duration_since(self.started_at) < window {
                    return NamedCatalogs::EVERY;
                }
                NamedCatalogs(CATALOGS.map(|catalog| self.changed_within(catalog, window, now)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ledger() -> (CatalogLedger, Instant) {
        let started_at = Instant::now();
        (CatalogLedger::new(7, started_at), started_at)
    }

    fn named(catalogs: &[Catalog]) -> NamedCatalogs {
        NamedCatalogs(CATALOGS.map(|catalog| catalogs.contains(&catalog)))
    }

    #[test]
    fn clients_with_revisions_reload_only_catalogs_that_moved() {
        let (mut ledger, started_at) = ledger();
        let held = HeldCatalogs::Revisions(ledger.revisions());
        assert!(ledger.changed_since(held, started_at).is_empty());
        ledger.record(Catalog::Projects, started_at);
        ledger.record(Catalog::Projects, started_at);
        assert_eq!(
            ledger.changed_since(held, started_at),
            named(&[Catalog::Projects])
        );
        let held = HeldCatalogs::Revisions(ledger.revisions());
        assert!(ledger.changed_since(held, started_at).is_empty());
    }

    #[test]
    fn revisions_from_another_process_or_no_claim_reload_everything() {
        let (ledger, started_at) = ledger();
        let other_process = CatalogLedger::new(8, started_at).revisions();
        assert_eq!(
            ledger.changed_since(HeldCatalogs::Revisions(other_process), started_at),
            NamedCatalogs::EVERY
        );
        assert_eq!(
            ledger.changed_since(HeldCatalogs::Unknown, started_at),
            NamedCatalogs::EVERY
        );
    }

    #[test]
    fn a_launching_client_reloads_catalogs_changed_while_it_held_them() {
        let (mut ledger, started_at) = ledger();
        let held_for = HeldCatalogs::HeldFor(Duration::from_secs(2));
        let early = started_at + Duration::from_secs(5);
        assert_eq!(
            ledger.changed_since(held_for, early),
            NamedCatalogs::EVERY,
            "a server younger than the window cannot know earlier changes"
        );
        ledger.record(Catalog::Profiles, started_at + Duration::from_secs(60));
        ledger.record(Catalog::Projects, started_at + Duration::from_secs(100));
        let now = started_at + Duration::from_secs(105);
        assert_eq!(
            ledger.changed_since(held_for, now),
            named(&[Catalog::Projects])
        );
        assert!(
            ledger
                .changed_since(held_for, started_at + Duration::from_secs(200))
                .is_empty()
        );
    }

    #[test]
    fn revisions_survive_the_wire() {
        let (mut ledger, started_at) = ledger();
        ledger.record(Catalog::TerminalConfiguration, started_at);
        let revisions = ledger.revisions();
        assert_eq!(
            CatalogRevisions::from(pb::CatalogRevisions::from(revisions)),
            revisions
        );
        let response = named(&[Catalog::TerminalConfiguration]).response(revisions);
        assert!(response.terminal_configuration && !response.profiles && !response.projects);
    }
}
