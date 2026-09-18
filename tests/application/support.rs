mod database;
mod profiles;

pub(crate) use database::TestDatabase;
use mimux_models::{ProfileId, ProfileName, ProjectId};
pub(crate) use profiles::{ProfileFixture, ProjectFixture, profile_project_ids};

pub(crate) fn profile_id(value: i64) -> ProfileId {
    ProfileId::try_new(value).unwrap()
}

pub(crate) fn profile_name(value: &str) -> ProfileName {
    ProfileName::try_new(value).unwrap()
}

pub(crate) fn project_id(value: &str) -> ProjectId {
    ProjectId::try_new(value).unwrap()
}
