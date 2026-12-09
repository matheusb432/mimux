//! Usage display choices native surfaces share with the pet, saved in his usage widget's file
//! beside its placement and appearance, which only the pet reads. Every writer patches its own
//! fields under one lock, so no writer overwrites another's change with a stale copy.

use std::{
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use mimux_models::claude_usage::ClaudeAccountName;
use mimux_wire::usage_display::{
    ACCOUNTS_SHOWN_FIELD, AGENT_ROWS_FIELD, AccountVisibility, AccountsShown, SHARED_FIELDS,
    SIDEBAR_WINDOWS_FIELD, SUBAGENT_MARK_FIELD, SidebarAgentRows, SidebarSubagentMark,
    SidebarUsageWindows, UsageDisplayChoices, decode_pet_usage_display_choices,
};
use serde::Serialize;
use serde_json::{Map, Value};

use super::pet_state::{self, FILE_BYTES_MAX, PetStateDirectory, USAGE_WIDGET_FILE_NAME};

const LOCK_FILE_NAME: &str = "desk-usage.lock";
/// Writers hold the lock only to read and replace one small file.
const LOCK_ATTEMPTS_MAX: u32 = 100;
const LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(5);

/// Reads the saved choices; missing or invalid ones take their defaults, which show every
/// account. Re-read on refresh so settings changes apply without a new server usage snapshot.
#[must_use]
pub fn choices() -> UsageDisplayChoices {
    PetStateDirectory::from_environment().map_or_default(|state| read_choices(&state))
}

/// The saved choices in `state`, including older files; missing or invalid ones take their
/// defaults.
#[must_use]
pub fn read_choices(state: &PetStateDirectory) -> UsageDisplayChoices {
    state
        .readable_file_path(USAGE_WIDGET_FILE_NAME)
        .and_then(|path| pet_state::read(&path))
        .ok()
        .flatten()
        .map_or_default(|text| decode_pet_usage_display_choices(&text))
}

/// The saved account choices in `state`, including older files; missing or invalid ones show
/// every account.
#[must_use]
pub fn read_accounts_shown(state: &PetStateDirectory) -> AccountsShown {
    read_choices(state).accounts_shown
}

/// The file every writer saves to, for a surface that watches it.
#[must_use]
pub fn saved_path(state: &PetStateDirectory) -> PathBuf {
    state.file_path(USAGE_WIDGET_FILE_NAME)
}

/// Saves one account's choice in the environment's state directory, keeping every other saved
/// field, and returns the choices now saved.
pub fn save_account_visibility(
    name: ClaudeAccountName,
    visibility: AccountVisibility,
) -> Result<AccountsShown, SaveUsageWidgetError> {
    let state =
        PetStateDirectory::from_environment().ok_or(SaveUsageWidgetError::StateHomeUnknown)?;
    save_account_visibility_in(&state, name, visibility)
}

/// Saves one account's choice in `state`, keeping every other saved field, and returns the
/// choices now saved.
pub fn save_account_visibility_in(
    state: &PetStateDirectory,
    name: ClaudeAccountName,
    visibility: AccountVisibility,
) -> Result<AccountsShown, SaveUsageWidgetError> {
    update(state, |fields| {
        let shown = UsageDisplayChoices::from_saved_fields(fields)
            .accounts_shown
            .with_visibility(name, visibility);
        let shown = serde_json::to_value(shown).map_err(SaveUsageWidgetError::Encode)?;
        fields.insert(ACCOUNTS_SHOWN_FIELD.to_owned(), shown);
        Ok(())
    })
    .map(|choices| choices.accounts_shown)
}

/// Saves which windows the Agents sidebar shows in `state`, keeping every other saved field, and
/// returns the choices now saved.
pub fn save_sidebar_windows_in(
    state: &PetStateDirectory,
    sidebar_windows: SidebarUsageWindows,
) -> Result<UsageDisplayChoices, SaveUsageWidgetError> {
    save_shared_field_in(state, SIDEBAR_WINDOWS_FIELD, sidebar_windows)
}

/// Saves how much the Agents sidebar's rows show in `state`, keeping every other saved field, and
/// returns the choices now saved.
pub fn save_agent_rows_in(
    state: &PetStateDirectory,
    agent_rows: SidebarAgentRows,
) -> Result<UsageDisplayChoices, SaveUsageWidgetError> {
    save_shared_field_in(state, AGENT_ROWS_FIELD, agent_rows)
}

/// Saves how the Agents sidebar's rows mark their running subagents in `state`, keeping every
/// other saved field, and returns the choices now saved.
pub fn save_subagent_mark_in(
    state: &PetStateDirectory,
    subagent_mark: SidebarSubagentMark,
) -> Result<UsageDisplayChoices, SaveUsageWidgetError> {
    save_shared_field_in(state, SUBAGENT_MARK_FIELD, subagent_mark)
}

fn save_shared_field_in(
    state: &PetStateDirectory,
    field: &'static str,
    value: impl Serialize,
) -> Result<UsageDisplayChoices, SaveUsageWidgetError> {
    update(state, |fields| {
        let saved = serde_json::to_value(value).map_err(SaveUsageWidgetError::Encode)?;
        fields.insert(field.to_owned(), saved);
        Ok(())
    })
}

/// Replaces the pet's own fields with `placement`'s, keeping the choices other surfaces share, and
/// returns the saved account choices.
pub fn save_placement(
    state: &PetStateDirectory,
    placement: &impl Serialize,
) -> Result<AccountsShown, SaveUsageWidgetError> {
    let Value::Object(mut placement) =
        serde_json::to_value(placement).map_err(SaveUsageWidgetError::Encode)?
    else {
        return Err(SaveUsageWidgetError::PlacementNotObject);
    };
    update(state, |fields| {
        for field in SHARED_FIELDS {
            placement.remove(field);
            if let Some(shared) = fields.remove(field) {
                placement.insert(field.to_owned(), shared);
            }
        }
        *fields = std::mem::take(&mut placement);
        Ok(())
    })
    .map(|choices| choices.accounts_shown)
}

/// Why the usage widget's file was left as it was.
#[derive(Debug, thiserror::Error)]
pub enum SaveUsageWidgetError {
    #[error("no state directory: set XDG_STATE_HOME or HOME")]
    StateHomeUnknown,
    #[error("could not copy Clawd's legacy state into {}", path.display())]
    LegacyCopy {
        path: PathBuf,
        #[source]
        error: io::Error,
    },
    #[error("could not lock {}", path.display())]
    Lock {
        path: PathBuf,
        #[source]
        error: io::Error,
    },
    #[error("{} stayed locked by another writer", path.display())]
    LockBusy { path: PathBuf },
    #[error("could not read {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        error: io::Error,
    },
    #[error("could not encode the usage widget's settings")]
    Encode(#[source] serde_json::Error),
    #[error("the usage widget's placement is not a JSON object")]
    PlacementNotObject,
    #[error("saving would grow {} past {FILE_BYTES_MAX} bytes", path.display())]
    TooLarge { path: PathBuf },
    #[error("could not save {}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        error: io::Error,
    },
}

/// Copies the legacy state first, so a first save here never strands the pet's other files, then
/// changes the saved fields under the lock. A file that is not one Clawd wrote counts as empty.
fn update(
    state: &PetStateDirectory,
    change: impl FnOnce(&mut Map<String, Value>) -> Result<(), SaveUsageWidgetError>,
) -> Result<UsageDisplayChoices, SaveUsageWidgetError> {
    state
        .copy_legacy_state()
        .map_err(|error| SaveUsageWidgetError::LegacyCopy {
            path: state.path(),
            error,
        })?;
    let directory = state.path();
    fs::create_dir_all(&directory).map_err(|error| SaveUsageWidgetError::Write {
        path: directory,
        error,
    })?;
    let _lock = lock(&state.file_path(LOCK_FILE_NAME))?;
    let path = saved_path(state);
    let mut fields = match pet_state::read(&path) {
        Ok(text) => text
            .and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
            .unwrap_or_default(),
        Err(error) if error.kind() == io::ErrorKind::FileTooLarge => Map::new(),
        Err(error) => return Err(SaveUsageWidgetError::Read { path, error }),
    };
    change(&mut fields)?;
    let bytes = serde_json::to_vec(&fields).map_err(SaveUsageWidgetError::Encode)?;
    if bytes.len() as u64 > FILE_BYTES_MAX {
        return Err(SaveUsageWidgetError::TooLarge { path });
    }
    pet_state::write_atomically(&path, &bytes)
        .map_err(|error| SaveUsageWidgetError::Write { path, error })?;
    Ok(UsageDisplayChoices::from_saved_fields(&fields))
}

/// The lock every writer of the file holds, released when the returned file closes.
fn lock(path: &Path) -> Result<File, SaveUsageWidgetError> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|error| SaveUsageWidgetError::Lock {
            path: path.to_owned(),
            error,
        })?;
    for attempt in 1..=LOCK_ATTEMPTS_MAX {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if attempt < LOCK_ATTEMPTS_MAX => {
                std::thread::sleep(LOCK_RETRY_INTERVAL);
            }
            Err(TryLockError::WouldBlock) => break,
            Err(TryLockError::Error(error)) => {
                return Err(SaveUsageWidgetError::Lock {
                    path: path.to_owned(),
                    error,
                });
            }
        }
    }
    Err(SaveUsageWidgetError::LockBusy {
        path: path.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use mimux_wire::usage_display::AccountVisibility;

    use super::*;

    fn name(text: &str) -> ClaudeAccountName {
        ClaudeAccountName::try_new(text.to_owned()).unwrap()
    }

    fn state() -> io::Result<(tempfile::TempDir, PetStateDirectory)> {
        let home = tempfile::tempdir()?;
        let state = PetStateDirectory::in_state_home(home.path().to_owned());
        Ok((home, state))
    }

    fn saved(state: &PetStateDirectory) -> serde_json::Value {
        serde_json::from_slice(&fs::read(saved_path(state)).unwrap()).unwrap()
    }

    #[test]
    fn reads_live_choices_and_only_uses_legacy_before_current_directory_exists()
    -> std::io::Result<()> {
        let (home, state) = state()?;
        let legacy = home.path().join("clawd-stage");
        fs::create_dir(&legacy)?;
        fs::write(
            legacy.join("desk-usage.json"),
            r#"{"accounts_shown":{"kind":"picked","accounts":["work"]}}"#,
        )?;
        assert_eq!(
            read_accounts_shown(&state).visibility(&name("main")),
            AccountVisibility::Hide
        );
        fs::create_dir(state.path())?;
        assert_eq!(read_accounts_shown(&state), AccountsShown::default());
        let path = saved_path(&state);
        fs::write(
            &path,
            r#"{"accounts_shown":{"mode_default":"show","accounts":{"work":"only-when-current"}}}"#,
        )?;
        assert_eq!(
            read_accounts_shown(&state).visibility(&name("work")),
            AccountVisibility::OnlyWhenCurrent
        );
        fs::write(&path, r#"{"accounts_shown":{"kind":"all"}}"#)?;
        assert_eq!(
            read_accounts_shown(&state).visibility(&name("work")),
            AccountVisibility::Show
        );
        fs::write(&path, "invalid")?;
        assert_eq!(read_accounts_shown(&state), AccountsShown::default());
        fs::write(&path, vec![b' '; 4097])?;
        assert_eq!(read_accounts_shown(&state), AccountsShown::default());
        Ok(())
    }

    #[test]
    fn an_account_choice_keeps_the_pets_fields_and_absent_accounts() -> anyhow::Result<()> {
        let (_home, state) = state()?;
        fs::create_dir(state.path())?;
        fs::write(
            saved_path(&state),
            r#"{"position":{"x":4,"y":9},"style":"card","is_five_hour_shown":true,
                "accounts_shown":{"mode_default":"show","accounts":{"gone":"hide"}}}"#,
        )?;

        let shown = save_account_visibility_in(&state, name("main"), AccountVisibility::Hide)?;
        let shown_after = save_account_visibility_in(&state, name("alt"), AccountVisibility::Hide)?;

        assert_eq!(shown.visibility(&name("alt")), AccountVisibility::Show);
        assert_eq!(read_accounts_shown(&state), shown_after);
        assert_eq!(
            saved(&state),
            serde_json::json!({
                "position": {"x": 4, "y": 9},
                "style": "card",
                "is_five_hour_shown": true,
                "accounts_shown": {
                    "mode_default": "show",
                    "accounts": {"alt": "hide", "gone": "hide", "main": "hide"}
                }
            })
        );
        Ok(())
    }

    #[test]
    fn a_placement_save_keeps_choices_another_writer_saved() -> anyhow::Result<()> {
        let (_home, state) = state()?;
        save_account_visibility_in(&state, name("work"), AccountVisibility::OnlyWhenCurrent)?;
        save_sidebar_windows_in(&state, SidebarUsageWindows::WeekWithFiveHour)?;
        save_agent_rows_in(&state, SidebarAgentRows::Compact)?;
        let saved_choices = save_subagent_mark_in(&state, SidebarSubagentMark::Trail)?;
        assert_eq!(saved_choices.agent_rows, SidebarAgentRows::Compact);
        assert_eq!(saved_choices.subagent_mark, SidebarSubagentMark::Trail);
        let outdated_placement = serde_json::json!({
            "position": {"x": 1, "y": 2},
            "accounts_shown": {"mode_default": "hide", "accounts": {}},
            "sidebar_windows": "fuller",
            "agent_rows": "detailed",
            "subagent_mark": "orbit"
        });

        let shown = save_placement(&state, &outdated_placement)?;

        assert_eq!(
            shown.visibility(&name("work")),
            AccountVisibility::OnlyWhenCurrent
        );
        assert_eq!(
            saved(&state),
            serde_json::json!({
                "position": {"x": 1, "y": 2},
                "accounts_shown": {
                    "mode_default": "show",
                    "accounts": {"work": "only-when-current"}
                },
                "sidebar_windows": "week-with-five-hour",
                "agent_rows": "compact",
                "subagent_mark": "trail"
            })
        );
        assert!(matches!(
            save_placement(&state, &[1]),
            Err(SaveUsageWidgetError::PlacementNotObject)
        ));
        Ok(())
    }

    #[test]
    fn a_legacy_choice_is_saved_in_the_current_form_after_copying_the_legacy_state()
    -> anyhow::Result<()> {
        let (home, state) = state()?;
        let legacy = home.path().join("clawd-stage");
        fs::create_dir(&legacy)?;
        fs::write(legacy.join("desk-scale.json"), "200")?;
        fs::write(
            legacy.join("desk-usage.json"),
            r#"{"offset_x_px":3,"offset_y_px":4,"is_visible":true,
                "accounts_shown":{"kind":"picked","accounts":["work"]}}"#,
        )?;

        save_account_visibility_in(&state, name("main"), AccountVisibility::OnlyWhenCurrent)?;

        assert_eq!(
            fs::read_to_string(state.file_path("desk-scale.json"))?,
            "200"
        );
        assert_eq!(
            saved(&state),
            serde_json::json!({
                "offset_x_px": 3,
                "offset_y_px": 4,
                "is_visible": true,
                "accounts_shown": {
                    "mode_default": "hide",
                    "accounts": {"main": "only-when-current", "work": "show"}
                }
            })
        );
        Ok(())
    }

    #[test]
    fn every_account_can_be_hidden_and_an_unreadable_file_starts_empty() -> anyhow::Result<()> {
        let (_home, state) = state()?;
        fs::create_dir(state.path())?;
        fs::write(saved_path(&state), "not json")?;

        save_account_visibility_in(&state, name("main"), AccountVisibility::Hide)?;
        let shown = save_account_visibility_in(&state, name("alt"), AccountVisibility::Hide)?;

        assert_eq!(shown.visibility(&name("main")), AccountVisibility::Hide);
        assert_eq!(shown.visibility(&name("alt")), AccountVisibility::Hide);
        assert!(!shown.is_placeholder_shown());
        Ok(())
    }

    #[test]
    fn concurrent_writers_each_keep_their_change() -> anyhow::Result<()> {
        let (_home, state) = state()?;
        let names = ["one", "two", "three", "four", "five", "six"];
        let write = |index: usize, text: &str| {
            for _ in 0..10 {
                save_account_visibility_in(&state, name(text), AccountVisibility::Hide).unwrap();
                save_placement(&state, &serde_json::json!({ "position": index })).unwrap();
            }
        };
        std::thread::scope(|scope| {
            for (index, text) in names.into_iter().enumerate() {
                scope.spawn(move || write(index, text));
            }
        });

        let shown = read_accounts_shown(&state);
        for text in names {
            assert_eq!(shown.visibility(&name(text)), AccountVisibility::Hide);
        }
        Ok(())
    }

    #[test]
    fn a_save_that_would_outgrow_the_file_leaves_it_unchanged() -> anyhow::Result<()> {
        let (_home, state) = state()?;
        let filler = "x".repeat(usize::try_from(FILE_BYTES_MAX)?);
        save_placement(&state, &serde_json::json!({ "note": "kept" }))?;

        assert!(matches!(
            save_placement(&state, &serde_json::json!({ "note": filler })),
            Err(SaveUsageWidgetError::TooLarge { .. })
        ));
        assert_eq!(saved(&state), serde_json::json!({ "note": "kept" }));
        Ok(())
    }
}
