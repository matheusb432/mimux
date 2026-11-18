//! Keeps the default project scope in its own file in the data root.
//! Data snapshots copy only the database and configuration, so the scope stays on this machine.

use std::{
    fs,
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use gtl_application::ports::{ProjectScopeDocumentError, ProjectScopeLoadError, ProjectScopeStore};
use gtl_models::projects::{catalogue::ProjectId, scope::ProjectScope};
use serde::{Deserialize, Serialize};

pub const PROJECT_SCOPE_FILE_NAME: &str = "project-scope.json";
const PROJECT_SCOPE_FILE_BYTES_MAX: u64 = 64 * 1024;

#[derive(Debug, Clone)]
pub struct ProjectScopeFile {
    path: PathBuf,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProjectScopeDocument {
    project_ids: Vec<ProjectId>,
}

impl ProjectScopeFile {
    #[must_use]
    pub fn in_data_root(data_root: &Path) -> Self {
        Self {
            path: data_root.join(PROJECT_SCOPE_FILE_NAME),
        }
    }

    fn read_bytes(&self) -> Result<Option<Vec<u8>>, ProjectScopeLoadError> {
        let file = match fs::File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(anyhow::Error::new(error)
                    .context(format!("opening {}", self.path.display()))
                    .into());
            }
        };
        let mut bytes = Vec::new();
        file.take(PROJECT_SCOPE_FILE_BYTES_MAX + 1)
            .read_to_end(&mut bytes)
            .with_context(|| format!("reading {}", self.path.display()))?;
        if u64::try_from(bytes.len()).map_or(true, |length| length > PROJECT_SCOPE_FILE_BYTES_MAX) {
            return Err(self
                .invalid(anyhow::anyhow!(
                    "the file exceeds {PROJECT_SCOPE_FILE_BYTES_MAX} bytes"
                ))
                .into());
        }
        Ok(Some(bytes))
    }

    fn invalid(&self, source: anyhow::Error) -> ProjectScopeDocumentError {
        ProjectScopeDocumentError::new(self.path.clone(), source)
    }

    fn write(&self, scope: &ProjectScope) -> anyhow::Result<()> {
        let parent = self
            .path
            .parent()
            .context("the project scope path has no parent directory")?;
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        let mut document = serde_json::to_vec_pretty(&ProjectScopeDocument {
            project_ids: scope.as_slice().to_vec(),
        })
        .context("serializing the project scope")?;
        document.push(b'\n');
        let mut temporary = tempfile::NamedTempFile::new_in(parent)
            .with_context(|| format!("creating a temporary file in {}", parent.display()))?;
        temporary
            .write_all(&document)
            .and_then(|()| temporary.as_file().sync_all())
            .with_context(|| format!("writing {}", temporary.path().display()))?;
        temporary
            .persist(&self.path)
            .map_err(|error| error.error)
            .with_context(|| format!("replacing {}", self.path.display()))?;
        Ok(())
    }

    fn remove(&self) -> anyhow::Result<()> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).with_context(|| format!("removing {}", self.path.display())),
        }
    }
}

impl ProjectScopeStore for ProjectScopeFile {
    fn load(&self) -> Result<Option<ProjectScope>, ProjectScopeLoadError> {
        let Some(bytes) = self.read_bytes()? else {
            return Ok(None);
        };
        let document = serde_json::from_slice::<ProjectScopeDocument>(&bytes)
            .map_err(|error| self.invalid(error.into()))?;
        ProjectScope::try_new(document.project_ids)
            .map(Some)
            .map_err(|error| self.invalid(error.into()).into())
    }

    fn replace(&self, scope: Option<&ProjectScope>) -> anyhow::Result<()> {
        match scope {
            Some(scope) => self.write(scope),
            None => self.remove(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(ids: &[&str]) -> ProjectScope {
        ProjectScope::try_new(
            ids.iter()
                .map(|id| ProjectId::try_new(*id).unwrap())
                .collect(),
        )
        .unwrap()
    }

    #[test]
    fn replace_stores_a_sorted_scope_and_clearing_removes_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let store = ProjectScopeFile::in_data_root(&directory.path().join("data"));
        assert_eq!(store.load().unwrap(), None);

        store.replace(Some(&scope(&["WEB", "API"]))).unwrap();

        assert_eq!(store.load().unwrap(), Some(scope(&["API", "WEB"])));
        assert_eq!(
            fs::read_to_string(&store.path).unwrap(),
            "{\n  \"project_ids\": [\n    \"API\",\n    \"WEB\"\n  ]\n}\n"
        );
        store.replace(None).unwrap();
        assert!(!store.path.exists());
        assert_eq!(store.load().unwrap(), None);
        store.replace(None).unwrap();
    }

    #[test]
    fn load_reports_each_invalid_document_with_its_path() {
        let directory = tempfile::tempdir().unwrap();
        let store = ProjectScopeFile::in_data_root(directory.path());
        let oversized = format!(
            r#"{{"project_ids": ["API"]}}{}"#,
            " ".repeat(usize::try_from(PROJECT_SCOPE_FILE_BYTES_MAX).unwrap())
        );
        for document in [
            "not json",
            r#"{"project_ids": []}"#,
            r#"{"project_ids": ["API", "API"]}"#,
            r#"{"project_ids": ["api"]}"#,
            r#"{"project_ids": ["API"], "profile": "work"}"#,
            oversized.as_str(),
        ] {
            fs::write(&store.path, document).unwrap();

            let error = store.load().unwrap_err();

            assert!(
                matches!(&error, ProjectScopeLoadError::InvalidDocument(error) if error.path() == store.path),
                "{document:.40} was not reported as invalid: {error:?}"
            );
        }
    }
}
