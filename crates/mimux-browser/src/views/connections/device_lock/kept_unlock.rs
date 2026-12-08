//! The unlock this tab holds, in session storage so it lasts while the tab does, with when the page
//! was last hidden by the wall clock, which keeps counting while the device sleeps.

use std::{fmt, str::FromStr};

use jiff::{SignedDuration, Timestamp};
use mimux_models::connections::device_lock::{DeviceUnlock, UnlockToken};

use crate::shared::browser_storage::BrowserStorageKey;

const UNLOCK_STORAGE_KEY: BrowserStorageKey<KeptUnlock> =
    BrowserStorageKey::new("mimux.device.unlock.v1");
const HIDDEN_AT_STORAGE_KEY: BrowserStorageKey<HiddenAt> =
    BrowserStorageKey::new("mimux.device.hiddenAt.v1");

/// How long the page may stay hidden before its unlock no longer counts.
pub(crate) const HIDDEN_RELOCK_AFTER: SignedDuration = SignedDuration::from_mins(5);

fn session_storage() -> Option<web_sys::Storage> {
    web_sys::window().and_then(|window| window.session_storage().ok().flatten())
}

/// The unlock this tab keeps.
pub(crate) fn load() -> Option<DeviceUnlock> {
    let storage = session_storage()?;
    UNLOCK_STORAGE_KEY
        .read(&storage)
        .ok()
        .flatten()
        .map(|kept| kept.0)
}

/// The token of the unlock this tab keeps, which its calls send.
pub(crate) fn token() -> Option<UnlockToken> {
    load().map(|unlock| unlock.token)
}

/// When the page was hidden, while it has not returned since.
pub(crate) fn hidden_at() -> Option<Timestamp> {
    let storage = session_storage()?;
    HIDDEN_AT_STORAGE_KEY
        .read(&storage)
        .ok()
        .flatten()
        .map(|hidden| hidden.0)
}

/// Keeps `unlock` for this tab, as shown now.
pub(crate) fn keep(unlock: &DeviceUnlock) {
    let Some(storage) = session_storage() else {
        return;
    };
    let _ = UNLOCK_STORAGE_KEY.write(&storage, &KeptUnlock(unlock.clone()));
    let _ = HIDDEN_AT_STORAGE_KEY.remove(&storage);
}

/// Forgets this tab's unlock.
pub(crate) fn forget() {
    let Some(storage) = session_storage() else {
        return;
    };
    let _ = UNLOCK_STORAGE_KEY.remove(&storage);
    let _ = HIDDEN_AT_STORAGE_KEY.remove(&storage);
}

/// Notes that the page went out of sight at `now`, keeping the earlier time when it already was.
pub(crate) fn note_hidden(now: Timestamp) {
    let Some(storage) = session_storage() else {
        return;
    };
    if HIDDEN_AT_STORAGE_KEY
        .read(&storage)
        .ok()
        .flatten()
        .is_none()
    {
        let _ = HIDDEN_AT_STORAGE_KEY.write(&storage, &HiddenAt(now));
    }
}

/// Notes that the page is in sight again with its unlock still usable.
pub(crate) fn note_shown() {
    if let Some(storage) = session_storage() {
        let _ = HIDDEN_AT_STORAGE_KEY.remove(&storage);
    }
}

/// Whether an `unlock` still opens the app at `now` for a page hidden since `hidden_at`: it must
/// not have expired, and the page must not have stayed hidden longer than
/// [`HIDDEN_RELOCK_AFTER`]; a clock that reads earlier than when the page was hidden moved back,
/// so the time hidden is unknown and the unlock no longer counts.
pub(crate) fn is_usable(
    now: Timestamp,
    unlock: Option<&DeviceUnlock>,
    hidden_at: Option<Timestamp>,
) -> bool {
    let Some(unlock) = unlock else {
        return false;
    };
    if now >= unlock.expires_at {
        return false;
    }
    match hidden_at {
        None => true,
        Some(hidden_at) => now >= hidden_at && now.duration_since(hidden_at) <= HIDDEN_RELOCK_AFTER,
    }
}

/// An unlock as session storage keeps it: its expiry in Unix seconds, then the token.
struct KeptUnlock(DeviceUnlock);

impl FromStr for KeptUnlock {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (expires_at, token) = value.split_once(' ').ok_or(())?;
        Ok(Self(DeviceUnlock {
            token: UnlockToken::parse(token.to_owned()).map_err(|_| ())?,
            expires_at: Timestamp::from_second(expires_at.parse().map_err(|_| ())?)
                .map_err(|_| ())?,
        }))
    }
}

impl fmt::Display for KeptUnlock {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} {}",
            self.0.expires_at.as_second(),
            self.0.token.expose()
        )
    }
}

/// When the page was hidden, in Unix milliseconds.
struct HiddenAt(Timestamp);

impl FromStr for HiddenAt {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Timestamp::from_millisecond(value.parse().map_err(|_| ())?)
            .map(Self)
            .map_err(|_| ())
    }
}

impl fmt::Display for HiddenAt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0.as_millisecond())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + second).unwrap()
    }

    fn unlock(expires_at: Timestamp) -> DeviceUnlock {
        DeviceUnlock {
            token: UnlockToken::parse("bm90LWEtcmVhbC10b2tlbg".to_owned()).unwrap(),
            expires_at,
        }
    }

    #[test]
    fn a_kept_unlock_reads_back_its_token_and_expiry() {
        let kept = KeptUnlock(unlock(at(60))).to_string();
        let read = kept.parse::<KeptUnlock>().unwrap().0;
        assert_eq!(read.token.expose(), "bm90LWEtcmVhbC10b2tlbg");
        assert_eq!(read.expires_at, at(60));
        for damaged in ["", "1800000060", "soon bm90", "1800000060 not a token!"] {
            assert!(damaged.parse::<KeptUnlock>().is_err(), "{damaged}");
        }
        let hidden = HiddenAt(at(5)).to_string();
        assert_eq!(hidden.parse::<HiddenAt>().map(|hidden| hidden.0), Ok(at(5)));
    }

    #[test]
    fn an_unlock_opens_the_app_until_it_expires() {
        let kept = unlock(at(100));
        assert!(!is_usable(at(0), None, None));
        assert!(is_usable(at(0), Some(&kept), None));
        assert!(is_usable(at(99), Some(&kept), None));
        assert!(!is_usable(at(100), Some(&kept), None));
    }

    #[test]
    fn a_page_hidden_over_five_minutes_or_whose_clock_moved_back_locks_again() {
        let kept = unlock(at(10_000));
        let five_minutes = 5 * 60;
        assert!(is_usable(at(five_minutes), Some(&kept), Some(at(0))));
        assert!(!is_usable(at(five_minutes + 1), Some(&kept), Some(at(0))));
        assert!(!is_usable(at(0), Some(&kept), Some(at(1))));
    }
}
