use serde::Deserialize;

pub(crate) mod list;
pub(crate) mod read;

#[derive(Deserialize)]
pub(crate) struct PathQuery {
    #[serde(default)]
    pub(crate) path: Option<String>,
}
