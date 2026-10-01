//! Comparison budgets judged on the per-launch series a comparison table shows.
//!
//! A budget compares the median of a row's per-launch values with its limit. The table estimates
//! the same series, so the verdict and the table agree about which launches count. From three
//! launches on, the median ignores one disturbed launch, and unlike a maximum or a percentile
//! pooled across launches, it does not grow stricter as `--launches` increases.

use std::fmt;

use crate::statistics::median;

/// How far a row's median across launches may rise before a comparison run fails.
///
/// Limits and allowances use the row's unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Budget {
    /// The current median must not exceed this value.
    Ceiling(f64),
    /// The current median may exceed the baseline median by the larger of `factor` times it and
    /// `increase` more.
    Growth { factor: f64, increase: f64 },
}

impl Budget {
    /// Allows the current median to exceed the baseline median by `increase`.
    #[must_use]
    pub const fn increase(increase: f64) -> Self {
        Self::Growth {
            factor: 1.0,
            increase,
        }
    }

    /// Allows the current median to reach `factor` times the baseline median.
    #[must_use]
    pub const fn factor(factor: f64) -> Self {
        Self::Growth {
            factor,
            increase: 0.0,
        }
    }

    /// Judges the median of `current` against this budget; `baseline` is `None` without one.
    #[must_use]
    pub fn verdict(self, baseline: Option<&[f64]>, current: &[f64]) -> BudgetVerdict {
        let limit = match self {
            Self::Ceiling(ceiling) => ceiling,
            Self::Growth { factor, increase } => {
                let Some(baseline) = baseline else {
                    return BudgetVerdict::NoBaseline;
                };
                let Some(baseline_median) = median(baseline) else {
                    return BudgetVerdict::Breached(BudgetBreach::Unmeasured);
                };
                (baseline_median * factor).max(baseline_median + increase)
            }
        };
        match median(current) {
            None => BudgetVerdict::Breached(BudgetBreach::Unmeasured),
            Some(median) if median <= limit => BudgetVerdict::Within { median, limit },
            // A NaN median or limit also lands here, so an unusable series fails closed.
            Some(median) => BudgetVerdict::Breached(BudgetBreach::Exceeded { median, limit }),
        }
    }
}

/// The outcome of one budgeted row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BudgetVerdict {
    Within {
        median: f64,
        limit: f64,
    },
    /// The row fails a comparison run.
    Breached(BudgetBreach),
    /// The budget is relative to a baseline this run does not have, as in a first `--update`.
    NoBaseline,
}

/// Why a budgeted row fails a comparison run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BudgetBreach {
    Exceeded {
        median: f64,
        limit: f64,
    },
    /// The current or baseline series has no values to judge.
    Unmeasured,
}

/// A budgeted comparison row that fails the run.
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetFailure {
    pub group: String,
    pub metric: String,
    pub breach: BudgetBreach,
}

impl fmt::Display for BudgetFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}, {}: ", self.group, self.metric)?;
        match self.breach {
            BudgetBreach::Exceeded { median, limit } => {
                write!(
                    formatter,
                    "median {median:.3} exceeds the {limit:.3} budget"
                )
            }
            BudgetBreach::Unmeasured => formatter.write_str("no values to judge"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Budget, BudgetBreach, BudgetVerdict};

    #[test]
    fn ceilings_judge_the_current_median_without_a_baseline() {
        assert_eq!(
            Budget::Ceiling(100.0).verdict(None, &[80.0, 90.0, 95.0]),
            BudgetVerdict::Within {
                median: 90.0,
                limit: 100.0
            }
        );
        assert_eq!(
            Budget::Ceiling(100.0).verdict(None, &[101.0, 102.0]),
            BudgetVerdict::Breached(BudgetBreach::Exceeded {
                median: 101.5,
                limit: 100.0
            })
        );
    }

    #[test]
    fn one_disturbed_launch_does_not_fail_a_budget() {
        let verdict = Budget::Ceiling(100.0).verdict(None, &[90.0, 250.0, 92.0]);

        assert!(
            matches!(verdict, BudgetVerdict::Within { .. }),
            "{verdict:?}"
        );
    }

    #[test]
    fn growth_allows_the_larger_of_its_factor_and_increase() {
        let growth = Budget::Growth {
            factor: 1.5,
            increase: 8.0,
        };

        // Half of 10 is 5, so the 8 increase sets the limit at 18.
        assert_eq!(
            growth.verdict(Some(&[8.0, 10.0, 12.0]), &[17.0, 18.0, 19.0]),
            BudgetVerdict::Within {
                median: 18.0,
                limit: 18.0
            }
        );
        // Half of 100 is 50, so the factor sets the limit at 150.
        assert_eq!(
            growth.verdict(Some(&[100.0, 100.0]), &[140.0, 160.0, 170.0]),
            BudgetVerdict::Breached(BudgetBreach::Exceeded {
                median: 160.0,
                limit: 150.0
            })
        );
    }

    #[test]
    fn missing_values_fail_but_a_missing_baseline_is_only_unjudged() {
        let increase = Budget::increase(1.0);
        let unmeasured = BudgetVerdict::Breached(BudgetBreach::Unmeasured);

        assert_eq!(increase.verdict(Some(&[1.0]), &[]), unmeasured);
        assert_eq!(increase.verdict(Some(&[]), &[1.0]), unmeasured);
        assert_eq!(increase.verdict(None, &[1.0]), BudgetVerdict::NoBaseline);
    }

    #[test]
    fn unusable_values_fail_closed() {
        let breached = |verdict| matches!(verdict, BudgetVerdict::Breached(_));

        assert!(breached(Budget::Ceiling(1.0).verdict(None, &[f64::NAN])));
        assert!(breached(
            Budget::factor(1.25).verdict(Some(&[f64::NAN]), &[1.0])
        ));
    }
}
