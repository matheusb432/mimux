//! Baseline and current comparison tables for custom benchmark reports.
//!
//! Cells follow tinybench's mean ± relative margin of error at 95% confidence. Every row's Welch's
//! t-test belongs to one family: the change column marks a difference only when its p-value
//! survives Benjamini–Hochberg adjustment at a 5% false discovery rate across the table. Launches
//! are the independent samples: iterations within one launch share a process and cache state, so
//! pooling them would report launch-to-launch drift as a significant change.

use std::{collections::BTreeMap, fmt};

use comfy_table::{Cell, CellAlignment, Color, Table, presets::UTF8_FULL_CONDENSED};

use crate::{
    budget::{Budget, BudgetBreach, BudgetFailure, BudgetVerdict},
    statistics::{Estimate, adjusted_significance, estimate, mean, welch_p_value},
};

const FALSE_DISCOVERY_RATE: f64 = 0.05;
const LEGEND: &str = "~ no significant change · ▲/▼ significant increase/decrease (Welch t-tests, 5% false discovery rate across rows) · red regression · green improvement";
const BUDGET_LEGEND: &str = "budget: median of the per-launch values against its limit";

/// Which direction of change is a regression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Polarity {
    /// Costs such as time, CPU, or memory, where an increase is a regression.
    LowerIsBetter,
    /// Diagnostic counts whose changes are reported without judgment.
    Neutral,
}

/// A named measurement of one sample, such as a launch or a gesture.
pub struct Metric<S> {
    pub name: &'static str,
    pub polarity: Polarity,
    /// Fails a comparison run when the row's per-launch median exceeds it.
    pub budget: Option<Budget>,
    pub measure: fn(&S) -> f64,
}

/// Compares a report's metrics with its baseline, one row per workload metric.
pub struct Comparison<'report, R: ?Sized> {
    title: String,
    baseline: Option<&'report R>,
    current: &'report R,
    rows: Vec<Row>,
}

struct Row {
    group: String,
    metric: String,
    polarity: Polarity,
    budget: Option<Budget>,
    /// One value per launch, as are `current` values.
    baseline: Option<Vec<f64>>,
    current: Vec<f64>,
}

impl Row {
    fn verdict(&self) -> Option<BudgetVerdict> {
        self.budget
            .map(|budget| budget.verdict(self.baseline.as_deref(), &self.current))
    }
}

impl<'report, R: ?Sized> Comparison<'report, R> {
    /// Starts a comparison; without a baseline the table shows only current values.
    pub fn new(
        title: impl Into<String>,
        baseline: Option<&'report R>,
        current: &'report R,
    ) -> Self {
        Self {
            title: title.into(),
            baseline,
            current,
            rows: Vec::new(),
        }
    }

    /// Adds one row per metric over the samples `select` picks, each sample being one launch.
    pub fn metrics<S>(
        &mut self,
        group: &str,
        metrics: &[Metric<S>],
        select: impl for<'sample> Fn(&'sample R) -> Vec<&'sample S>,
    ) -> &mut Self {
        for metric in metrics {
            let measure = metric.measure;
            self.row(group, metric, |report| {
                select(report).into_iter().map(measure).collect()
            });
        }
        self
    }

    /// Adds one row per metric, averaging the samples that share a `launch` before comparing.
    pub fn metrics_by_launch<S>(
        &mut self,
        group: &str,
        metrics: &[Metric<S>],
        launch: fn(&S) -> usize,
        select: impl for<'sample> Fn(&'sample R) -> Vec<&'sample S>,
    ) -> &mut Self {
        for metric in metrics {
            let measure = metric.measure;
            self.row(group, metric, |report| {
                launch_means(&select(report), launch, measure)
            });
        }
        self
    }

    /// Lists the budgeted rows that fail a comparison run.
    #[must_use]
    pub fn budget_failures(&self) -> Vec<BudgetFailure> {
        self.rows
            .iter()
            .filter_map(|row| match row.verdict()? {
                BudgetVerdict::Breached(breach) => Some(BudgetFailure {
                    group: row.group.clone(),
                    metric: row.metric.clone(),
                    breach,
                }),
                BudgetVerdict::Within { .. } | BudgetVerdict::NoBaseline => None,
            })
            .collect()
    }

    fn row<S>(&mut self, group: &str, metric: &Metric<S>, per_launch: impl Fn(&R) -> Vec<f64>) {
        self.rows.push(Row {
            group: group.to_owned(),
            metric: metric.name.to_owned(),
            polarity: metric.polarity,
            budget: metric.budget,
            baseline: self.baseline.map(&per_launch),
            current: per_launch(self.current),
        });
    }

    fn budgeted(&self) -> bool {
        self.rows.iter().any(|row| row.budget.is_some())
    }

    fn table(&self) -> Table {
        let mut table = Table::new();
        table.load_style(UTF8_FULL_CONDENSED.with_rounded_corners());
        if std::env::var_os("NO_COLOR").is_some() {
            table.force_no_tty();
        }
        let mut header = vec!["Workload", "Metric", "Samples"];
        header.extend(if self.baseline.is_some() {
            ["Baseline", "Current", "Change"].as_slice()
        } else {
            ["Current"].as_slice()
        });
        if self.budgeted() {
            header.push("Budget");
        }
        table.set_header(header);
        let mut previous_group = None;
        for (row, significant) in self.rows.iter().zip(self.significance()) {
            let group = if previous_group == Some(row.group.as_str()) {
                ""
            } else {
                row.group.as_str()
            };
            previous_group = Some(row.group.as_str());
            let mut cells = vec![Cell::new(group)];
            cells.extend(self.row_cells(row, significant));
            table.add_row(cells);
        }
        for column in table.column_iter_mut().skip(2) {
            column.set_cell_alignment(CellAlignment::Right);
        }
        table
    }

    /// Renders one row after its workload cell.
    fn row_cells(&self, row: &Row, significant: bool) -> Vec<Cell> {
        let mut cells = vec![Cell::new(&row.metric), Cell::new(sample_counts(row))];
        if let Some(baseline) = &row.baseline {
            cells.push(Cell::new(estimate_text(estimate(baseline))));
        }
        cells.push(Cell::new(estimate_text(estimate(&row.current))));
        if let Some(baseline) = &row.baseline {
            let change = change(baseline, &row.current, row.polarity, significant);
            cells.push(colored_cell(change.text, change.color));
        }
        if self.budgeted() {
            let (text, color) = budget_text(row.verdict());
            cells.push(colored_cell(text, color));
        }
        cells
    }

    /// Adjusts every compared row's p-value as one family, so the chance of a false mark does not
    /// grow with the row count.
    fn significance(&self) -> Vec<bool> {
        let p_values = self
            .rows
            .iter()
            .map(|row| {
                row.baseline
                    .as_deref()
                    .and_then(|baseline| welch_p_value(baseline, &row.current))
            })
            .collect::<Vec<_>>();
        let tested = p_values.iter().flatten().copied().collect::<Vec<_>>();
        let mut adjusted = adjusted_significance(&tested, FALSE_DISCOVERY_RATE).into_iter();
        p_values
            .iter()
            .map(|p_value| p_value.is_some() && adjusted.next().unwrap_or(false))
            .collect()
    }
}

impl<R: ?Sized> fmt::Display for Comparison<'_, R> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(formatter, "{}", self.title)?;
        write!(formatter, "{}", self.table())?;
        if self.baseline.is_some() {
            write!(formatter, "\n{LEGEND}")?;
        }
        if self.budgeted() {
            write!(formatter, "\n{BUDGET_LEGEND}")?;
        }
        Ok(())
    }
}

fn colored_cell(text: String, color: Option<Color>) -> Cell {
    let cell = Cell::new(text);
    match color {
        Some(color) => cell.fg(color),
        None => cell,
    }
}

fn budget_text(verdict: Option<BudgetVerdict>) -> (String, Option<Color>) {
    match verdict {
        None => (String::new(), None),
        Some(BudgetVerdict::Within { median, limit }) => (
            format!("{} ≤ {}", value_text(median), value_text(limit)),
            None,
        ),
        Some(BudgetVerdict::Breached(BudgetBreach::Exceeded { median, limit })) => (
            format!("{} > {}", value_text(median), value_text(limit)),
            Some(Color::Red),
        ),
        Some(BudgetVerdict::Breached(BudgetBreach::Unmeasured)) => {
            ("unmeasured".to_owned(), Some(Color::Red))
        }
        Some(BudgetVerdict::NoBaseline) => ("n/a".to_owned(), None),
    }
}

fn launch_means<S>(samples: &[&S], launch: fn(&S) -> usize, measure: fn(&S) -> f64) -> Vec<f64> {
    let mut launches = BTreeMap::<usize, Vec<f64>>::new();
    for sample in samples {
        launches
            .entry(launch(sample))
            .or_default()
            .push(measure(sample));
    }
    launches.into_values().filter_map(mean).collect()
}

fn sample_counts(row: &Row) -> String {
    match &row.baseline {
        Some(baseline) if baseline.len() != row.current.len() => {
            format!("{} → {}", baseline.len(), row.current.len())
        }
        _ => row.current.len().to_string(),
    }
}

fn estimate_text(estimate: Option<Estimate>) -> String {
    let Some(estimate) = estimate else {
        return "n/a".to_owned();
    };
    let mean = value_text(estimate.mean);
    match estimate.relative_margin_percent {
        Some(margin) => format!("{mean} ± {margin:.2}%"),
        None => format!("{mean} ± n/a"),
    }
}

/// Keeps three to four significant digits across microseconds and mebibytes alike.
fn value_text(value: f64) -> String {
    if value.abs() >= 100.0 {
        format!("{value:.1}")
    } else if value.abs() >= 1.0 {
        format!("{value:.2}")
    } else {
        format!("{value:.3}")
    }
}

struct Change {
    text: String,
    color: Option<Color>,
}

fn change(baseline: &[f64], current: &[f64], polarity: Polarity, significant: bool) -> Change {
    let (Some(before), Some(after)) = (estimate(baseline), estimate(current)) else {
        return Change {
            text: "n/a".to_owned(),
            color: None,
        };
    };
    let percent = if before.mean == 0.0 {
        if after.mean == 0.0 {
            "0.0%".to_owned()
        } else {
            "new".to_owned()
        }
    } else {
        format!(
            "{:+.1}%",
            (after.mean - before.mean) / before.mean.abs() * 100.0
        )
    };
    if !significant {
        return Change {
            text: format!("{percent} ~"),
            color: Some(Color::DarkGrey),
        };
    }
    let increased = after.mean > before.mean;
    let color = match polarity {
        Polarity::LowerIsBetter if increased => Some(Color::Red),
        Polarity::LowerIsBetter => Some(Color::Green),
        Polarity::Neutral => None,
    };
    Change {
        text: format!("{percent} {}", if increased { "▲" } else { "▼" }),
        color,
    }
}

#[cfg(test)]
mod tests {
    use comfy_table::Color;

    use super::{Comparison, Metric, Polarity, change, launch_means};
    use crate::budget::{Budget, BudgetBreach, BudgetFailure};

    // Welch's t-test reference example 1: p = 0.021.
    const WELCH_FIRST: [f64; 15] = [
        27.5, 21.0, 19.0, 23.6, 17.0, 17.9, 16.9, 20.1, 21.9, 22.6, 23.1, 19.6, 19.0, 21.7, 21.4,
    ];
    const WELCH_SECOND: [f64; 15] = [
        27.1, 22.0, 20.8, 23.4, 23.4, 23.5, 25.8, 22.0, 24.8, 20.2, 21.9, 22.1, 22.9, 20.5, 24.4,
    ];

    #[test]
    fn significant_cost_increases_are_red_regressions() {
        let change = change(
            &[10.0, 10.1, 9.9],
            &[20.0, 20.1, 19.9],
            Polarity::LowerIsBetter,
            true,
        );

        assert_eq!(change.text, "+100.0% ▲");
        assert_eq!(change.color, Some(Color::Red));
    }

    #[test]
    fn insignificant_changes_are_marked_unchanged() {
        let change = change(
            &[45.5, 45.7, 62.0],
            &[44.7, 72.7, 47.0],
            Polarity::LowerIsBetter,
            false,
        );

        assert_eq!(change.text, "+7.3% ~");
    }

    #[test]
    fn neutral_metrics_mark_direction_without_judgment() {
        let change = change(&[5.0, 5.1, 4.9], &[2.0, 2.1, 1.9], Polarity::Neutral, true);

        assert_eq!(change.text, "-60.0% ▼");
        assert_eq!(change.color, None);
    }

    const VALUE: Metric<f64> = Metric {
        name: "metric",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |value| *value,
    };

    /// Builds a comparison with one `metric` row per series index, each value being one launch.
    fn comparison<'report>(
        baseline: Option<&'report Vec<Vec<f64>>>,
        current: &'report Vec<Vec<f64>>,
        metric: &Metric<f64>,
    ) -> Comparison<'report, Vec<Vec<f64>>> {
        let mut comparison = Comparison::new("report", baseline, current);
        for index in 0..current.len() {
            comparison.metrics(
                &format!("workload {index}"),
                std::slice::from_ref(metric),
                |series| series[index].iter().collect(),
            );
        }
        comparison
    }

    #[test]
    fn a_lone_row_is_marked_at_its_own_p_value() {
        let (baseline, current) = (vec![WELCH_FIRST.to_vec()], vec![WELCH_SECOND.to_vec()]);

        assert_eq!(
            comparison(Some(&baseline), &current, &VALUE).significance(),
            [true]
        );
    }

    #[test]
    fn unchanged_rows_raise_the_bar_for_a_single_change() {
        let unchanged = vec![1.0, 2.0, 3.0];
        let mut baseline = vec![WELCH_FIRST.to_vec()];
        let mut current = vec![WELCH_SECOND.to_vec()];
        baseline.extend(std::iter::repeat_n(unchanged.clone(), 10));
        current.extend(std::iter::repeat_n(unchanged, 10));

        let significance = comparison(Some(&baseline), &current, &VALUE).significance();

        assert_eq!(significance, [false; 11]);
    }

    #[test]
    fn rows_that_change_together_share_the_false_discovery_budget() {
        let baseline = vec![WELCH_FIRST.to_vec(), WELCH_FIRST.to_vec()];
        let current = vec![WELCH_SECOND.to_vec(), WELCH_SECOND.to_vec()];

        assert_eq!(
            comparison(Some(&baseline), &current, &VALUE).significance(),
            [true, true]
        );
    }

    #[test]
    fn iterations_are_averaged_into_one_sample_per_launch() {
        let samples = [(1, 10.0), (2, 30.0), (1, 20.0), (2, 50.0)];
        let samples = samples.iter().collect::<Vec<_>>();

        let means = launch_means(&samples, |sample| sample.0, |sample| sample.1);

        assert_eq!(means, [15.0, 40.0]);
    }

    #[test]
    fn a_missing_baseline_shows_only_current_values() {
        let current = vec![vec![1.0, 2.0, 3.0]];

        let rendered = comparison(None, &current, &VALUE).to_string();

        assert!(rendered.contains("2.00 ± 124.21%"), "{rendered}");
        assert!(!rendered.contains("Change"), "{rendered}");
        assert!(!rendered.contains("Welch"), "{rendered}");
        assert!(!rendered.contains("Budget"), "{rendered}");
    }

    #[test]
    fn budget_failures_name_the_breached_rows() {
        let budgeted = Metric {
            budget: Some(Budget::increase(1.0)),
            ..VALUE
        };
        let baseline = vec![vec![10.0, 10.0, 10.0], vec![5.0, 5.0, 5.0]];
        let current = vec![vec![19.0, 20.0, 21.0], vec![5.0, 5.5, 6.0]];

        let comparison = comparison(Some(&baseline), &current, &budgeted);

        assert_eq!(
            comparison.budget_failures(),
            [BudgetFailure {
                group: "workload 0".to_owned(),
                metric: "metric".to_owned(),
                breach: BudgetBreach::Exceeded {
                    median: 20.0,
                    limit: 11.0
                },
            }]
        );
        let rendered = comparison.to_string();
        assert!(rendered.contains("20.00 > 11.00"), "{rendered}");
        assert!(rendered.contains("5.50 ≤ 6.00"), "{rendered}");
    }

    #[test]
    fn baseline_relative_budgets_wait_for_a_baseline() {
        let budgeted = Metric {
            budget: Some(Budget::increase(1.0)),
            ..VALUE
        };
        let current = vec![vec![19.0, 20.0, 21.0]];

        assert_eq!(
            comparison(None, &current, &budgeted).budget_failures(),
            Vec::<crate::budget::BudgetFailure>::new()
        );
    }
}
