//! Shared entities and value objects without runtime or I/O dependencies.

pub mod project;
pub mod tab_profiles;
pub mod terminal;

pub use project::{Project, ProjectError};
pub use tab_profiles::{
    TabProfile, TabProfileError, TabProfileName, TabProfiles, TabProfilesError,
};
pub use terminal::{SessionName, SessionNameError};
