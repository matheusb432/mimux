//! Command-line options shared by custom benchmark report runners.

use std::{fmt, ops::RangeInclusive, str::FromStr};

use clap::{CommandFactory as _, FromArgMatches as _, Parser};

use crate::custom_report::BaselineMode;

/// Options every custom report accepts after its `just` recipe.
#[derive(Debug, Parser)]
#[command(about = "Measure the benchmark workload and compare it with the local baseline")]
pub struct ReportOptions {
    /// Capture a replacement baseline instead of comparing with the existing one.
    #[arg(long)]
    update: bool,
    /// Independent launches to measure, from 2 to 10.
    #[arg(long, default_value_t = Launches::DEFAULT)]
    launches: Launches,
}

impl ReportOptions {
    /// Parses the process arguments, showing `recipe` in help and usage errors.
    ///
    /// Exits the process after printing help or a usage error.
    #[must_use]
    pub fn parse_for(recipe: &'static str) -> Self {
        let matches = Self::command().name(recipe).bin_name(recipe).get_matches();
        Self::from_arg_matches(&matches).unwrap_or_else(|error| error.exit())
    }

    #[must_use]
    pub const fn mode(&self) -> BaselineMode {
        if self.update {
            BaselineMode::Update
        } else {
            BaselineMode::Compare
        }
    }

    #[must_use]
    pub const fn launches(&self) -> Launches {
        self.launches
    }
}

/// How many independent launches a report measures.
///
/// Margins and Welch's t-test need two samples per series; ten bounds the run time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Launches(u8);

impl Launches {
    pub const DEFAULT: Self = Self(3);
    const MINIMUM: u8 = 2;
    const MAXIMUM: u8 = 10;

    #[must_use]
    pub fn count(self) -> usize {
        usize::from(self.0)
    }

    /// Launch numbers starting at one, for labels and sample records.
    #[must_use]
    pub fn numbers(self) -> RangeInclusive<usize> {
        1..=self.count()
    }
}

impl FromStr for Launches {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let bounds = || {
            format!(
                "launches must be a whole number from {} to {}",
                Self::MINIMUM,
                Self::MAXIMUM
            )
        };
        let count = value.parse::<u8>().map_err(|_| bounds())?;
        if (Self::MINIMUM..=Self::MAXIMUM).contains(&count) {
            Ok(Self(count))
        } else {
            Err(bounds())
        }
    }
}

impl fmt::Display for Launches {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;

    use super::{Launches, ReportOptions};
    use crate::custom_report::BaselineMode;

    #[test]
    fn defaults_to_comparing_three_launches() {
        let options = ReportOptions::try_parse_from(["report"]).unwrap();

        assert_eq!(options.mode(), BaselineMode::Compare);
        assert_eq!(options.launches(), Launches::DEFAULT);
    }

    #[test]
    fn accepts_update_and_launches_in_any_order() {
        let options =
            ReportOptions::try_parse_from(["report", "--launches", "10", "--update"]).unwrap();

        assert_eq!(options.mode(), BaselineMode::Update);
        assert_eq!(options.launches().count(), 10);
    }

    #[test]
    fn rejects_launch_counts_outside_two_to_ten() {
        for count in ["0", "1", "11", "three"] {
            assert!(
                ReportOptions::try_parse_from(["report", "--launches", count]).is_err(),
                "{count}"
            );
        }
    }
}
