//! Summaries, significance tests, and unit conversions shared by custom benchmark reports.

use std::time::Duration;

use num_traits::ToPrimitive as _;
use statrs::distribution::{ContinuousCDF as _, StudentsT};

const CONFIDENCE_QUANTILE: f64 = 0.975;

/// Mean of a measurement series with its 95% margin of error relative to the mean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    pub mean: f64,
    /// `None` when the mean is zero and the samples vary, so no relative margin exists.
    pub relative_margin_percent: Option<f64>,
}

/// Estimates the mean of `values` with a Student's t 95% confidence interval.
///
/// Returns `None` for fewer than two values, which have no sample variance.
#[must_use]
pub fn estimate(values: &[f64]) -> Option<Estimate> {
    let moments = Moments::from_values(values)?;
    let margin = student_t_quantile(moments.count - 1.0)? * moments.standard_error();
    let relative_margin_percent = if margin == 0.0 {
        Some(0.0)
    } else if moments.mean == 0.0 {
        None
    } else {
        Some(margin / moments.mean.abs() * 100.0)
    };
    Some(Estimate {
        mean: moments.mean,
        relative_margin_percent,
    })
}

/// Returns the two-sided Welch's t-test p-value for a difference between two series' means.
///
/// Returns `None` when either series has fewer than two values.
#[must_use]
pub fn welch_p_value(first: &[f64], second: &[f64]) -> Option<f64> {
    let (first, second) = (Moments::from_values(first)?, Moments::from_values(second)?);
    let (first_term, second_term) = (first.variance / first.count, second.variance / second.count);
    let standard_error_squared = first_term + second_term;
    let difference = first.mean - second.mean;
    if standard_error_squared == 0.0 {
        return Some(if difference == 0.0 { 1.0 } else { 0.0 });
    }
    let t = difference / standard_error_squared.sqrt();
    let freedom = standard_error_squared.powi(2)
        / (first_term.powi(2) / (first.count - 1.0) + second_term.powi(2) / (second.count - 1.0));
    let distribution = StudentsT::new(0.0, 1.0, freedom).ok()?;
    Some(2.0 * (1.0 - distribution.cdf(t.abs())))
}

/// Marks which of `p_values` remain significant under Benjamini–Hochberg false discovery rate
/// control, in input order.
///
/// A comparison table tests all of its rows at once, so an unadjusted `p < 0.05` marks about one
/// row in twenty of a no-change run. Benjamini–Hochberg keeps the expected share of false marks
/// among marked rows at or below `false_discovery_rate`. When nothing changed, every mark is false,
/// so the chance of marking any row is bounded by the same rate. Holm's family-wise control has the
/// same threshold for a single change, but it loses power when a real change moves several
/// correlated metrics together, such as style, layout, and total render time. Metrics measured on
/// shared launches are positively dependent, which keeps the procedure valid.
#[must_use]
pub fn adjusted_significance(p_values: &[f64], false_discovery_rate: f64) -> Vec<bool> {
    let mut ranked = (0..p_values.len()).collect::<Vec<_>>();
    ranked.sort_by(|first, second| p_values[*first].total_cmp(&p_values[*second]));
    let family_size = p_values.len().to_f64().unwrap_or(f64::INFINITY);
    // The step-up procedure accepts every p-value up to the largest rank within its threshold.
    let significant_count = ranked
        .iter()
        .enumerate()
        .rev()
        .find(|(position, index)| {
            (position + 1)
                .to_f64()
                .is_some_and(|rank| p_values[**index] <= rank / family_size * false_discovery_rate)
        })
        .map_or(0, |(position, _)| position + 1);
    let mut significant = vec![false; p_values.len()];
    for index in &ranked[..significant_count] {
        significant[*index] = true;
    }
    significant
}

/// Returns the arithmetic mean, or `None` for an empty series.
#[must_use]
pub fn mean(values: impl IntoIterator<Item = f64>) -> Option<f64> {
    let (sum, count) = values
        .into_iter()
        .fold((0.0, 0_usize), |(sum, count), value| {
            (sum + value, count + 1)
        });
    (count > 0).then(|| sum / count.to_f64().unwrap_or(f64::INFINITY))
}

/// Converts an integer measurement for floating-point summaries, rounding above 2^53.
#[must_use]
pub fn measurement_f64(value: u64) -> f64 {
    value.to_f64().unwrap_or(f64::INFINITY)
}

/// Records a duration in whole nanoseconds, saturating after about 584 years.
#[must_use]
pub fn duration_ns(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

#[must_use]
pub fn milliseconds_from_nanoseconds(nanoseconds: u64) -> f64 {
    measurement_f64(nanoseconds) / 1_000_000.0
}

#[must_use]
pub fn microseconds_from_nanoseconds(nanoseconds: u64) -> f64 {
    measurement_f64(nanoseconds) / 1_000.0
}

#[must_use]
pub fn mebibytes_from_bytes(bytes: u64) -> f64 {
    measurement_f64(bytes) / 1_048_576.0
}

struct Moments {
    count: f64,
    mean: f64,
    variance: f64,
}

impl Moments {
    fn from_values(values: &[f64]) -> Option<Self> {
        if values.len() < 2 {
            return None;
        }
        let count = values.len().to_f64()?;
        let mean = mean(values.iter().copied())?;
        let variance = values
            .iter()
            .map(|value| (value - mean).powi(2))
            .sum::<f64>()
            / (count - 1.0);
        Some(Self {
            count,
            mean,
            variance,
        })
    }

    fn standard_error(&self) -> f64 {
        (self.variance / self.count).sqrt()
    }
}

fn student_t_quantile(freedom: f64) -> Option<f64> {
    Some(
        StudentsT::new(0.0, 1.0, freedom)
            .ok()?
            .inverse_cdf(CONFIDENCE_QUANTILE),
    )
}

/// Returns the median, averaging the two middle values of an even-length series, or `None` for an
/// empty series.
#[must_use]
pub fn median(values: &[f64]) -> Option<f64> {
    let sorted = sorted(values);
    let middle = sorted.len() / 2;
    match sorted.len() {
        0 => None,
        length if length % 2 == 0 => Some(f64::midpoint(sorted[middle - 1], sorted[middle])),
        _ => Some(sorted[middle]),
    }
}

/// Returns the nearest-rank 95th percentile, or `None` for an empty series.
#[must_use]
pub fn percentile_95(values: &[f64]) -> Option<f64> {
    let sorted = sorted(values);
    let rank = sorted.len().saturating_mul(95).div_ceil(100);
    sorted.get(rank.checked_sub(1)?).copied()
}

fn sorted(values: &[f64]) -> Vec<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted
}

#[cfg(test)]
mod tests {
    use super::{adjusted_significance, estimate, median, percentile_95, welch_p_value};

    #[test]
    fn estimates_a_student_t_relative_margin() {
        let estimate = estimate(&[1.0, 2.0, 3.0]).unwrap();

        assert!((estimate.mean - 2.0).abs() < 1e-12);
        // t(0.975, 2) = 4.3027; the standard error is 1 / sqrt(3).
        let margin = estimate.relative_margin_percent.unwrap();
        assert!((margin - 124.21).abs() < 0.01, "{margin}");
    }

    #[test]
    fn constant_series_have_no_margin_and_single_values_no_estimate() {
        assert_eq!(
            estimate(&[0.0, 0.0, 0.0]).unwrap().relative_margin_percent,
            Some(0.0)
        );
        assert!(estimate(&[4.0]).is_none());
    }

    #[test]
    fn welch_p_value_matches_the_reference_example() {
        // Welch's t-test example 1: t = -2.46, df = 24.9, p = 0.021.
        let first = [
            27.5, 21.0, 19.0, 23.6, 17.0, 17.9, 16.9, 20.1, 21.9, 22.6, 23.1, 19.6, 19.0, 21.7,
            21.4,
        ];
        let second = [
            27.1, 22.0, 20.8, 23.4, 23.4, 23.5, 25.8, 22.0, 24.8, 20.2, 21.9, 22.1, 22.9, 20.5,
            24.4,
        ];

        let p = welch_p_value(&first, &second).unwrap();

        assert!((p - 0.021).abs() < 0.001, "{p}");
    }

    #[test]
    fn benjamini_hochberg_matches_the_reference_example() {
        // Benjamini and Hochberg (1995), section 4: 15 p-values at q = 0.05 reject the four
        // smallest, where Bonferroni rejects three. The order is shuffled to check the mapping.
        let p_values = [
            0.0459, 0.0001, 0.3240, 0.0095, 1.0, 0.0278, 0.0004, 0.4262, 0.0201, 0.5719, 0.0019,
            0.0298, 0.6528, 0.0344, 0.7590,
        ];

        let significant = adjusted_significance(&p_values, 0.05);

        let marked = p_values
            .iter()
            .zip(significant)
            .filter_map(|(p_value, significant)| significant.then_some(*p_value))
            .collect::<Vec<_>>();
        assert_eq!(marked, [0.0001, 0.0095, 0.0004, 0.0019]);
    }

    #[test]
    fn benjamini_hochberg_steps_up_to_the_largest_passing_rank() {
        // 0.04 exceeds the first-rank threshold 0.025, but both pass at rank two (0.05).
        assert_eq!(adjusted_significance(&[0.04, 0.04], 0.05), [true, true]);
        assert_eq!(adjusted_significance(&[0.04, 0.5], 0.05), [false, false]);
        assert_eq!(adjusted_significance(&[], 0.05), Vec::<bool>::new());
    }

    #[test]
    fn medians_average_the_two_middle_values_of_even_series() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), Some(2.5));
        assert_eq!(median(&[]), None);
    }

    #[test]
    fn percentile_95_uses_the_nearest_rank() {
        let values = (1..=20).rev().map(f64::from).collect::<Vec<_>>();

        assert_eq!(percentile_95(&values), Some(19.0));
        assert_eq!(percentile_95(&[5.0]), Some(5.0));
        assert_eq!(percentile_95(&[]), None);
    }

    #[test]
    fn welch_p_value_handles_constant_series() {
        assert_eq!(welch_p_value(&[3.0, 3.0], &[3.0, 3.0]), Some(1.0));
        assert_eq!(welch_p_value(&[3.0, 3.0], &[4.0, 4.0]), Some(0.0));
        assert!(welch_p_value(&[3.0], &[4.0, 4.0]).is_none());
    }
}
