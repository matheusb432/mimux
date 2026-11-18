//! Startup stage marks for the terminal startup benchmark.
//!
//! Without the `enabled` feature every macro expands to nothing, or to its work alone, so normal
//! builds carry neither the calls nor the stage names.

#[cfg(all(feature = "enabled", unix))]
#[doc(hidden)]
pub mod recording;

/// Appends the stage name with the time and process to `GTL_STAGE_TRACE_FILE`.
#[cfg(all(feature = "enabled", unix))]
#[macro_export]
macro_rules! mark {
    ($name:literal) => {
        $crate::recording::mark($name, "")
    };
    ($name:literal, $detail:expr) => {
        $crate::recording::mark($name, $detail)
    };
}

/// Adds the time `$work` takes to the named total, which [`flush_timers`] reports.
#[cfg(all(feature = "enabled", unix))]
#[macro_export]
macro_rules! timed {
    ($name:literal, $work:expr) => {{
        let started = $crate::recording::now_ns();
        let result = $work;
        $crate::recording::add_time($name, started);
        result
    }};
}

/// Reports and clears the totals [`timed`] gathered.
#[cfg(all(feature = "enabled", unix))]
#[macro_export]
macro_rules! flush_timers {
    () => {
        $crate::recording::flush_timers()
    };
}

#[cfg(not(all(feature = "enabled", unix)))]
#[macro_export]
macro_rules! mark {
    ($($ignored:tt)*) => {};
}

#[cfg(not(all(feature = "enabled", unix)))]
#[macro_export]
macro_rules! timed {
    ($name:literal, $work:expr) => {
        $work
    };
}

#[cfg(not(all(feature = "enabled", unix)))]
#[macro_export]
macro_rules! flush_timers {
    () => {};
}
