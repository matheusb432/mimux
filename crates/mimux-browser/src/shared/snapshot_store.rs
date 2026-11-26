//! Keeps what the app last showed of the workspace in browser storage, so a launch draws it before
//! the network answers, whichever box answers then. Each owner of shown data restores its entry
//! when it starts and follows its value; the store writes the followed values a few seconds after
//! they change and when the page is hidden, and keeps the last value of an owner that unmounted,
//! such as a Home section while another screen shows, until that owner follows it again.
//!
//! The snapshot lives in local storage rather than `IndexedDB` because the first frame must read it
//! synchronously and its bound, [`snapshot_format::SNAPSHOT_TEXT_LENGTH_MAX`], fits local storage's
//! quota beside the app's preferences.

pub(crate) mod snapshot_format;

use std::{cell::RefCell, rc::Rc};

use leptos::prelude::*;
use mimux_models::GatewayMachine;
use num_traits::ToPrimitive as _;
use send_wrapper::SendWrapper;

use self::snapshot_format::{SnapshotEntries, SnapshotEntryName, decode_snapshot, encode_snapshot};
use crate::shared::{
    browser_storage::local_storage,
    error::{log_warning, opaque_diagnostic},
    foreground::{ForegroundContext, ForegroundEvent, ForegroundSubscription},
};

const SNAPSHOT_STORAGE_KEY: &str = "mimux.snapshot.workspace";
/// Snapshots the app kept per server origin before it kept one of the workspace, each followed by
/// the origin it was saved from; the first launch that finds no workspace snapshot starts from one.
const LEGACY_SNAPSHOT_STORAGE_KEY_PREFIX: &str = "mimux.snapshot.https:";
const LEGACY_PLAIN_SNAPSHOT_STORAGE_KEY_PREFIX: &str = "mimux.snapshot.http:";
/// Coalesces bursts of changes, such as a launch's queries resolving, into one write.
const SNAPSHOT_WRITE_DELAY_MS: u32 = 3_000;

type SnapshotEncoder = Box<dyn Fn() -> Option<Vec<u8>>>;

struct SnapshotSource {
    id: u64,
    name: SnapshotEntryName,
    encode: SnapshotEncoder,
}

struct SnapshotState {
    restored: SnapshotEntries,
    /// What the next write saves of an entry no source has a current value for: the workspace
    /// snapshot's entries at launch, then each entry as last written. A migrated snapshot starts
    /// empty, so its per-origin entries reach the workspace snapshot only through their owners.
    kept: SnapshotEntries,
    sources: Vec<SnapshotSource>,
    next_source_id: u64,
    changed: bool,
    write_scheduled: bool,
    hidden_subscription: Option<ForegroundSubscription>,
}

/// The workspace's snapshot: the entries restored at launch and the values followed since.
#[derive(Clone, Copy)]
pub(crate) struct SnapshotStore {
    state: StoredValue<SendWrapper<Rc<RefCell<SnapshotState>>>>,
    saved: bool,
    stale: RwSignal<bool>,
    /// The machine whose sessions a snapshot migrated from the per-origin format names with no
    /// host; unknown for the workspace snapshot, whose entries name every session's machine.
    legacy_machine: StoredValue<GatewayMachine>,
}

impl SnapshotStore {
    /// Reads the workspace snapshot, or the first time, the per-origin snapshot of the first of
    /// `legacy_origins` that has one, with the machine its entries name with no host; the app
    /// forgets every per-origin snapshot then.
    pub(crate) fn load(legacy_origins: &[(&str, GatewayMachine)]) -> Self {
        let storage = local_storage();
        let mut legacy_machine = None;
        let text = storage.as_ref().and_then(|storage| {
            let workspace = storage.get_item(SNAPSHOT_STORAGE_KEY).ok().flatten();
            let legacy = take_legacy_snapshots(storage);
            workspace.or_else(|| {
                let (text, machine) = choose_legacy_snapshot(&legacy, legacy_origins)?;
                legacy_machine = Some(machine);
                Some(text)
            })
        });
        let restored = text
            .and_then(|text| {
                decode_snapshot(&text, mimux_wire::WIRE_CONTRACT)
                    .map_err(|error| {
                        log_warning("discarding the saved workspace snapshot", error);
                    })
                    .ok()
            })
            .unwrap_or_default();
        let saved = !restored.is_empty();
        let kept = if legacy_machine.is_some() {
            SnapshotEntries::default()
        } else {
            restored.clone()
        };
        Self {
            state: StoredValue::new(SendWrapper::new(Rc::new(RefCell::new(SnapshotState {
                restored,
                kept,
                sources: Vec::new(),
                next_source_id: 0,
                changed: false,
                write_scheduled: false,
                hidden_subscription: None,
            })))),
            saved,
            stale: RwSignal::new(saved),
            legacy_machine: StoredValue::new(legacy_machine.unwrap_or_default()),
        }
    }

    /// Provides the store and writes it whenever the page is hidden, which may be the last chance
    /// before the system ends the app.
    pub(crate) fn provide(self) {
        let subscription = expect_context::<ForegroundContext>().subscribe(move |event| {
            if let ForegroundEvent::Hidden = event {
                self.write();
            }
        });
        self.with_state(|state| state.hidden_subscription = Some(subscription));
        provide_context(self);
    }

    /// Whether the launch found a snapshot of the workspace.
    pub(crate) const fn has_saved_data(self) -> bool {
        self.saved
    }

    /// Whether the app still shows restored data that no answer from the server has replaced.
    pub(crate) fn showing_saved_data(self) -> Signal<bool> {
        self.stale.into()
    }

    /// The machine a migrated snapshot's entries name with no host.
    pub(crate) fn legacy_machine(self) -> GatewayMachine {
        self.legacy_machine.get_value()
    }

    /// Records that a box answered with current data.
    pub(crate) fn mark_fresh(self) {
        if self.stale.get_untracked() {
            self.stale.set(false);
        }
    }

    /// Decodes the restored `name` entry, or `None` when the snapshot lacks it or it is invalid.
    pub(crate) fn restore<M: prost::Message + Default>(self, name: SnapshotEntryName) -> Option<M> {
        self.with_state(|state| {
            let bytes = state.restored.get(name)?;
            M::decode(bytes)
                .map_err(|error| log_warning("discarding a saved snapshot entry", error))
                .ok()
        })
        .flatten()
    }

    /// Saves `encode`'s message as the `name` entry whenever `track`'s dependencies change after
    /// they first run, until the calling owner is disposed. `encode` runs at write time and returns
    /// `None` while there is nothing current to save, which keeps the restored entry.
    pub(crate) fn follow<M: prost::Message>(
        self,
        name: SnapshotEntryName,
        track: impl Fn() + 'static,
        encode: impl Fn() -> Option<M> + 'static,
    ) {
        let id = self
            .with_state(|state| {
                let id = state.next_source_id;
                state.next_source_id += 1;
                state.sources.push(SnapshotSource {
                    id,
                    name,
                    encode: Box::new(move || encode().map(|message| message.encode_to_vec())),
                });
                id
            })
            .unwrap_or_default();
        Effect::new(move |previous: Option<()>| {
            track();
            if previous.is_some() {
                self.schedule_write();
            }
        });
        on_cleanup(move || {
            self.with_state(|state| state.sources.retain(|source| source.id != id));
        });
    }

    fn with_state<T>(self, update: impl FnOnce(&mut SnapshotState) -> T) -> Option<T> {
        self.state
            .try_with_value(|state| update(&mut state.borrow_mut()))
    }

    fn schedule_write(self) {
        let schedule = self
            .with_state(|state| {
                state.changed = true;
                !std::mem::replace(&mut state.write_scheduled, true)
            })
            .unwrap_or_default();
        if schedule {
            leptos::task::spawn_local(async move {
                gloo_timers::future::TimeoutFuture::new(SNAPSHOT_WRITE_DELAY_MS).await;
                self.write();
            });
        }
    }

    /// Writes the followed values over the kept ones, when any changed since the last write.
    fn write(self) {
        let Some(text) = self
            .with_state(|state| {
                state.write_scheduled = false;
                if !std::mem::replace(&mut state.changed, false) {
                    return None;
                }
                for source in &state.sources {
                    keep_entry(
                        &mut state.kept,
                        &state.restored,
                        source.name,
                        (source.encode)(),
                    );
                }
                let saved_at_unix_ms = js_sys::Date::now().to_i64().unwrap_or_default();
                encode_snapshot(&state.kept, mimux_wire::WIRE_CONTRACT, saved_at_unix_ms)
            })
            .flatten()
        else {
            return;
        };
        let Some(storage) = local_storage() else {
            return;
        };
        let written = storage.set_item(SNAPSHOT_STORAGE_KEY, &text);
        if let Err(error) = written {
            log_warning(
                "saving the workspace snapshot failed",
                SnapshotWriteError(opaque_diagnostic(&error)),
            );
            let _ = storage.remove_item(SNAPSHOT_STORAGE_KEY);
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("browser storage refused the snapshot")]
struct SnapshotWriteError(#[source] anyhow::Error);

/// Keeps `name`'s current value, or while its source has none, what was kept or restored of it.
fn keep_entry(
    kept: &mut SnapshotEntries,
    restored: &SnapshotEntries,
    name: SnapshotEntryName,
    current: Option<Vec<u8>>,
) {
    let message = current.or_else(|| {
        (!kept.contains(name))
            .then(|| restored.get(name).map(<[u8]>::to_vec))
            .flatten()
    });
    if let Some(message) = message {
        kept.insert(name, message);
    }
}

/// Removes every per-origin snapshot, returning each with the origin it was saved from.
fn take_legacy_snapshots(storage: &web_sys::Storage) -> Vec<(String, String)> {
    let length = storage.length().unwrap_or_default();
    let keys = (0..length)
        .filter_map(|index| storage.key(index).ok().flatten())
        .filter(|key| {
            key.starts_with(LEGACY_SNAPSHOT_STORAGE_KEY_PREFIX)
                || key.starts_with(LEGACY_PLAIN_SNAPSHOT_STORAGE_KEY_PREFIX)
        })
        .collect::<Vec<_>>();
    keys.into_iter()
        .filter_map(|key| {
            let text = storage.get_item(&key).ok().flatten();
            let _ = storage.remove_item(&key);
            let origin = key.strip_prefix("mimux.snapshot.")?.to_owned();
            Some((origin, text?))
        })
        .collect()
}

/// Picks the per-origin snapshot saved from the first of `sources` that has one, with the
/// machine its entries name with no host.
fn choose_legacy_snapshot(
    snapshots: &[(String, String)],
    sources: &[(&str, GatewayMachine)],
) -> Option<(String, GatewayMachine)> {
    sources.iter().find_map(|(origin, machine)| {
        snapshots
            .iter()
            .find(|(saved_from, _)| saved_from == origin)
            .map(|(_, text)| (text.clone(), machine.clone()))
    })
}

/// A query's latest answer, or its previous one while a refresh fails, so a server that stops
/// answering leaves the shown data in place; the connection status reports the failure instead.
pub(crate) fn latest_answer<T: Clone, E>(
    next: Option<Result<T, E>>,
    previous: Option<&Option<Result<T, E>>>,
) -> Option<Result<T, E>> {
    match (next, previous) {
        (Some(Err(_)) | None, Some(Some(Ok(previous)))) => Some(Ok(previous.clone())),
        (next, _) => next,
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::MachineName;

    use super::{
        GatewayMachine, SnapshotEntries, SnapshotEntryName, choose_legacy_snapshot, keep_entry,
        latest_answer,
    };

    const BRANCHES: SnapshotEntryName = SnapshotEntryName::new("git_branches");

    #[test]
    fn a_source_with_nothing_current_keeps_its_last_value_then_the_restored_one() {
        let restored = SnapshotEntries::from_iter([(BRANCHES, vec![1])]);
        let mut kept = SnapshotEntries::default();
        keep_entry(&mut kept, &restored, BRANCHES, None);
        assert_eq!(kept.get(BRANCHES), Some([1].as_slice()));

        keep_entry(&mut kept, &restored, BRANCHES, Some(vec![2]));
        keep_entry(&mut kept, &restored, BRANCHES, None);
        assert_eq!(kept.get(BRANCHES), Some([2].as_slice()));

        let mut kept = SnapshotEntries::default();
        keep_entry(&mut kept, &SnapshotEntries::default(), BRANCHES, None);
        assert!(kept.is_empty());
    }

    #[test]
    fn a_migrated_snapshot_comes_from_the_box_the_app_calls_then_the_page_box() {
        let tower = GatewayMachine::new(Some(MachineName::try_new("tower".to_owned()).unwrap()));
        let gus = GatewayMachine::new(Some(MachineName::try_new("gus".to_owned()).unwrap()));
        let snapshots = vec![
            (
                "https://tower.example".to_owned(),
                "tower snapshot".to_owned(),
            ),
            ("https://gus.example".to_owned(), "gus snapshot".to_owned()),
        ];
        assert_eq!(
            choose_legacy_snapshot(
                &snapshots,
                &[
                    ("https://gus.example", gus.clone()),
                    ("https://tower.example", tower.clone())
                ]
            ),
            Some(("gus snapshot".to_owned(), gus))
        );
        assert_eq!(
            choose_legacy_snapshot(
                &snapshots,
                &[
                    ("https://rig.example", GatewayMachine::default()),
                    ("https://tower.example", tower.clone())
                ]
            ),
            Some(("tower snapshot".to_owned(), tower))
        );
        assert_eq!(
            choose_legacy_snapshot(
                &snapshots,
                &[("https://rig.example", GatewayMachine::default())]
            ),
            None
        );
    }

    #[test]
    fn a_failed_refresh_keeps_the_previous_answer_but_not_a_previous_failure() {
        let answered: Option<Result<i32, &str>> = Some(Ok(1));
        assert_eq!(
            latest_answer(Some(Err("timeout")), Some(&answered)),
            Some(Ok(1))
        );
        assert_eq!(latest_answer(None, Some(&answered)), Some(Ok(1)));
        assert_eq!(latest_answer(Some(Ok(2)), Some(&answered)), Some(Ok(2)));
        assert_eq!(
            latest_answer::<i32, _>(Some(Err("timeout")), Some(&Some(Err("refused")))),
            Some(Err("timeout"))
        );
        assert_eq!(latest_answer::<i32, &str>(None, None), None);
    }
}
