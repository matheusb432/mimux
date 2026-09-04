//! Exact integer summaries shared by custom benchmark reports.

use anyhow::{Result, ensure};

/// Returns the upper median from a non-empty integer series.
///
/// # Errors
///
/// Returns an error for an empty series.
pub fn median_u64(values: impl IntoIterator<Item = u64>) -> Result<u64> {
    let mut values = values.into_iter().collect::<Vec<_>>();
    ensure!(!values.is_empty(), "cannot summarize an empty series");
    values.sort_unstable();
    Ok(values[values.len() / 2])
}

/// Returns the nearest-rank percentile from a non-empty integer series.
///
/// # Errors
///
/// Returns an error for an empty series or a percentile above 100.
pub fn percentile_u64(values: &[u64], percentile: usize) -> Result<u64> {
    ensure!(!values.is_empty(), "cannot summarize an empty series");
    ensure!(percentile <= 100, "percentile must not exceed 100");
    let mut values = values.to_vec();
    values.sort_unstable();
    let rank = values.len().saturating_mul(percentile).div_ceil(100);
    Ok(values[rank.saturating_sub(1)])
}
