use super::{ExtensionFilterReader, ProjectComparisonReader};

/// Reads every preference the git module saves per repository: its comparison branch and
/// extension filter.
pub trait RepositoryPreferenceReader: ExtensionFilterReader + ProjectComparisonReader {}

impl<T: ExtensionFilterReader + ProjectComparisonReader> RepositoryPreferenceReader for T {}
