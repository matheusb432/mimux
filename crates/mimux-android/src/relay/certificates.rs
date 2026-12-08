//! Which certificates the relay's WebTransport listener serves and lists, decided from the wall
//! clock alone, since the phone's monotonic clock stops while it sleeps.
//!
//! Each week since the Unix epoch is a slot with one certificate, valid from a day before its week
//! starts until twelve days into it: browsers accept at most fourteen days for a pinned
//! certificate, the one in force has five days left at least, and a browser clock up to a day
//! behind still accepts it. The relay keeps the previous week's certificate while it lasts and
//! mints a year of weeks ahead, so a page that learned the hashes long ago still reaches the phone
//! while every computer sleeps.
//!
//! A wall clock that jumps, as one still behind at boot before the phone learns the time, makes the
//! relay mint the weeks around the time it shows beside the certificates it holds. Those stay until
//! they expire, so the hashes pages learned before the jump reach the phone again once the clock is
//! right; the relay keeps as many outside its schedule as the schedule holds, those valid soonest.

use std::{
    collections::BTreeSet,
    time::{SystemTime, UNIX_EPOCH},
};

const DAY_SECONDS: i64 = 24 * 60 * 60;
const SLOT_SECONDS: i64 = 7 * DAY_SECONDS;
const VALID_BEFORE_SLOT_SECONDS: i64 = DAY_SECONDS;
const VALID_INTO_SLOT_SECONDS: i64 = 12 * DAY_SECONDS;
/// The past weeks whose certificates the relay keeps while they are valid.
const SLOTS_BEHIND: i64 = 1;
/// The weeks ahead the relay keeps minted.
const SLOTS_AHEAD: i64 = 52;

/// When a certificate is valid, both ends included, in whole seconds since the Unix epoch.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(super) struct CertificateWindow {
    not_before: i64,
    not_after: i64,
}

/// What the relay does with its certificates at one moment.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct CertificatePlan {
    /// The certificate the listener serves: the one of the week in force.
    pub(super) serve: CertificateWindow,
    /// The schedule's certificates the relay lacks, earliest first.
    pub(super) mint: Vec<CertificateWindow>,
    /// The certificates the relay holds that expired, and those outside the schedule beyond the
    /// room it keeps for them, earliest first.
    pub(super) prune: Vec<CertificateWindow>,
}

impl CertificateWindow {
    const fn of_slot(slot: i64) -> Self {
        let start = slot.saturating_mul(SLOT_SECONDS);
        Self {
            not_before: start.saturating_sub(VALID_BEFORE_SLOT_SECONDS),
            not_after: start.saturating_add(VALID_INTO_SLOT_SECONDS),
        }
    }

    /// The window from `not_before` to `not_after`, or `None` when it ends before it starts.
    pub(super) const fn new(not_before: i64, not_after: i64) -> Option<Self> {
        if not_before <= not_after {
            Some(Self {
                not_before,
                not_after,
            })
        } else {
            None
        }
    }

    pub(super) const fn not_before(self) -> i64 {
        self.not_before
    }

    pub(super) const fn not_after(self) -> i64 {
        self.not_after
    }

    pub(super) const fn is_expired_at(self, second: i64) -> bool {
        second > self.not_after
    }

    /// How many seconds after `second` it becomes valid: none once it is.
    fn seconds_until_valid(self, second: i64) -> i64 {
        self.not_before.saturating_sub(second).max(0)
    }
}

/// The plan at `now` for a relay holding the certificates of the `held` windows.
pub(super) fn plan(now: SystemTime, held: &BTreeSet<CertificateWindow>) -> CertificatePlan {
    let second = unix_second(now);
    let slot = second.div_euclid(SLOT_SECONDS);
    let schedule = (slot.saturating_sub(SLOTS_BEHIND)..=slot.saturating_add(SLOTS_AHEAD))
        .map(CertificateWindow::of_slot)
        .collect::<Vec<_>>();
    let outside_room = schedule.len();
    let kept = schedule
        .into_iter()
        .filter(|window| !window.is_expired_at(second))
        .collect::<BTreeSet<_>>();
    let mut outside = held
        .iter()
        .copied()
        .filter(|window| !window.is_expired_at(second) && !kept.contains(window))
        .collect::<Vec<_>>();
    outside.sort_by_key(|window| (window.seconds_until_valid(second), *window));
    let crowded = outside.split_off(outside.len().min(outside_room));
    CertificatePlan {
        serve: CertificateWindow::of_slot(slot),
        mint: kept.difference(held).copied().collect(),
        prune: held
            .iter()
            .copied()
            .filter(|window| window.is_expired_at(second))
            .chain(crowded)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
    }
}

/// The windows of `held` the relay lists at `now`, in order: those not expired, and beyond
/// `count_max` of them those valid soonest, so the ones valid now come first.
pub(super) fn listed(
    now: SystemTime,
    held: impl IntoIterator<Item = CertificateWindow>,
    count_max: usize,
) -> Vec<CertificateWindow> {
    let second = unix_second(now);
    let mut unexpired = held
        .into_iter()
        .filter(|window| !window.is_expired_at(second))
        .collect::<Vec<_>>();
    unexpired.sort_by_key(|window| (window.seconds_until_valid(second), *window));
    unexpired.truncate(count_max);
    unexpired.sort_unstable();
    unexpired
}

/// `time` in whole seconds since the Unix epoch, rounded down.
pub(super) fn unix_second(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
        Err(before) => {
            let before = before.duration();
            let seconds = before
                .as_secs()
                .saturating_add(u64::from(before.subsec_nanos() > 0));
            i64::try_from(seconds).map_or(i64::MIN, |seconds| -seconds)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    use super::{
        CertificateWindow, DAY_SECONDS, SLOT_SECONDS, SLOTS_AHEAD, listed, plan, unix_second,
    };

    /// Thursday 2026-12-03T00:00:00Z, the start of week 2970 since the Unix epoch, which began on a
    /// Thursday.
    const WEEK: i64 = 2970;
    const WEEK_START: i64 = WEEK * SLOT_SECONDS;

    const NO_WINDOWS: [CertificateWindow; 0] = [];

    fn at(second: i64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(u64::try_from(second).unwrap())
    }

    fn held_after(now: SystemTime) -> BTreeSet<CertificateWindow> {
        plan(now, &BTreeSet::new()).mint.into_iter().collect()
    }

    #[test]
    fn the_week_in_forces_certificate_has_five_days_left_and_admits_a_clock_a_day_behind() {
        for second in (WEEK_START..WEEK_START + SLOT_SECONDS).step_by(3_600) {
            let serve = plan(at(second), &BTreeSet::new()).serve;
            assert!(
                serve.not_before() <= second - DAY_SECONDS,
                "a browser a day behind at {second}"
            );
            assert!(
                serve.not_after() - second >= 5 * DAY_SECONDS,
                "five days left at {second}"
            );
            assert_eq!(serve.not_after() - serve.not_before(), 13 * DAY_SECONDS);
        }
        assert_eq!(
            plan(at(WEEK_START), &BTreeSet::new()).serve,
            plan(at(WEEK_START + SLOT_SECONDS - 1), &BTreeSet::new()).serve
        );
        assert_ne!(
            plan(at(WEEK_START), &BTreeSet::new()).serve,
            plan(at(WEEK_START + SLOT_SECONDS), &BTreeSet::new()).serve
        );
    }

    #[test]
    fn a_relay_without_certificates_mints_last_weeks_while_it_lasts_and_a_year_ahead() {
        let start = plan(at(WEEK_START), &BTreeSet::new());
        assert_eq!(
            start.mint.len(),
            1 + 1 + usize::try_from(SLOTS_AHEAD).unwrap()
        );
        assert_eq!(start.mint[0].not_after(), WEEK_START + 5 * DAY_SECONDS);
        assert_eq!(start.mint[1], start.serve);
        assert_eq!(
            start.mint.last().unwrap().not_before(),
            WEEK_START + SLOTS_AHEAD * SLOT_SECONDS - DAY_SECONDS
        );
        assert_eq!(start.prune, NO_WINDOWS);

        let late_in_the_week = plan(at(WEEK_START + 6 * DAY_SECONDS), &BTreeSet::new());
        assert_eq!(
            late_in_the_week.mint[0], late_in_the_week.serve,
            "last week's certificate expired a day ago"
        );
    }

    #[test]
    fn a_week_later_the_relay_mints_one_more_and_prunes_what_expired() {
        let held = held_after(at(WEEK_START));
        let mut with_others = held.clone();
        let expired = CertificateWindow::new(WEEK_START, WEEK_START + DAY_SECONDS).unwrap();
        let unexpired = CertificateWindow::new(
            WEEK_START + 400 * DAY_SECONDS,
            WEEK_START + 401 * DAY_SECONDS,
        )
        .unwrap();
        with_others.extend([expired, unexpired]);

        let next_week = plan(
            at(WEEK_START + SLOT_SECONDS + 6 * DAY_SECONDS),
            &with_others,
        );

        assert_eq!(
            next_week.mint,
            [CertificateWindow::of_slot(WEEK + 1 + SLOTS_AHEAD)]
        );
        assert_eq!(
            next_week.prune,
            [
                CertificateWindow::of_slot(WEEK - 1),
                CertificateWindow::of_slot(WEEK),
                expired,
            ]
        );
        assert_eq!(plan(at(WEEK_START + 3_600), &held).mint, NO_WINDOWS);
        assert_eq!(plan(at(WEEK_START + 3_600), &held).prune, NO_WINDOWS);
    }

    #[test]
    fn a_clock_that_jumps_back_and_returns_leaves_the_certificates_minted_before_it() {
        let held = held_after(at(WEEK_START));
        let behind = at(WEEK_START - 520 * SLOT_SECONDS + 3 * DAY_SECONDS);

        let at_boot = plan(behind, &held);

        assert_eq!(
            at_boot.prune, NO_WINDOWS,
            "the certificates pages learned stay"
        );
        assert_eq!(
            at_boot.mint.len(),
            held.len(),
            "the weeks around the time it shows"
        );
        let mut after_boot = held.clone();
        after_boot.extend(at_boot.mint.iter().copied());

        let corrected = plan(at(WEEK_START + 3_600), &after_boot);

        assert_eq!(corrected.serve, plan(at(WEEK_START), &held).serve);
        assert_eq!(corrected.mint, NO_WINDOWS);
        assert_eq!(
            corrected.prune, at_boot.mint,
            "the weeks of the wrong time expired"
        );
    }

    #[test]
    fn beyond_the_schedule_the_relay_keeps_as_many_as_it_holds_those_valid_soonest() {
        let present = held_after(at(WEEK_START));
        let decade_ago = at(WEEK_START - 520 * SLOT_SECONDS);
        let mut held = present.clone();
        held.extend(held_after(decade_ago));
        let two_decades_ago = at(WEEK_START - 1_040 * SLOT_SECONDS);

        let jumped_again = plan(two_decades_ago, &held);

        assert_eq!(
            jumped_again.prune,
            present.into_iter().collect::<Vec<_>>(),
            "the ones valid latest go"
        );
        assert_eq!(jumped_again.mint.len(), held_after(decade_ago).len());
    }

    #[test]
    fn past_the_count_a_listing_keeps_the_certificates_valid_now_and_soonest() {
        let present = held_after(at(WEEK_START));
        let behind = at(WEEK_START - 520 * SLOT_SECONDS);
        let around_the_wrong_time = held_after(behind);
        let mut held = present.clone();
        held.extend(around_the_wrong_time.iter().copied());

        let shown = listed(behind, held.iter().copied(), 64);

        assert_eq!(shown.len(), 64);
        assert!(shown.contains(&plan(behind, &held).serve));
        assert!(shown.is_sorted());
        assert!(
            around_the_wrong_time
                .iter()
                .all(|window| shown.contains(window))
        );
        assert_eq!(
            listed(at(WEEK_START), present.iter().copied(), 64),
            present.iter().copied().collect::<Vec<_>>(),
            "the schedule alone fits"
        );
    }

    #[test]
    fn a_relay_that_slept_for_weeks_serves_the_week_in_force_and_fills_the_gap_ahead() {
        let held = held_after(at(WEEK_START));
        let woken = at(WEEK_START + 5 * SLOT_SECONDS + 3_600);

        let plan = plan(woken, &held);

        assert_eq!(plan.serve, CertificateWindow::of_slot(WEEK + 5));
        assert!(held.contains(&plan.serve), "minted weeks ago");
        assert_eq!(plan.mint.len(), 5);
        assert_eq!(plan.prune.len(), 5);
    }

    #[test]
    fn a_time_before_the_epoch_counts_down_from_it() {
        assert_eq!(unix_second(UNIX_EPOCH - Duration::from_millis(1_500)), -2);
        assert_eq!(unix_second(UNIX_EPOCH + Duration::from_millis(1_500)), 1);
    }
}
