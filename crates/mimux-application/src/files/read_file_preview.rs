use mimux_models::files::FilePreviewPath;

use super::{
    open_file_preview::FilePreviewScope,
    read_file::{self, FileContents, ReadFile},
};
use crate::ports::FileSystem;

pub struct ReadFilePreview {
    pub scope: FilePreviewScope,
    pub path: FilePreviewPath,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Read(#[from] read_file::Error),
    #[error("the file is outside this preview's directory")]
    OutsideDirectory,
    #[error("the file path cannot be represented in a preview URL")]
    UnsupportedPath,
}

pub fn execute(
    query: &ReadFilePreview,
    file_system: &dyn FileSystem,
) -> Result<FileContents, Error> {
    let requested = query.scope.directory().join(query.path.as_str());
    let raw = requested.to_str().ok_or(Error::UnsupportedPath)?.to_owned();
    let (raw, opened) = read_file::open(
        ReadFile {
            path: Some(
                mimux_models::files::AbsoluteFilePath::try_new(raw)
                    .map_err(read_file::Error::from)?,
            ),
        },
        file_system,
    )?;
    if !opened.path().starts_with(query.scope.directory()) {
        return Err(Error::OutsideDirectory);
    }
    Ok(read_file::read_opened(
        raw,
        opened,
        read_file::MAX_READ_BYTES,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{open_file_preview, read_file_preview, test_support::TempFileSystem};

    #[test]
    fn preview_reads_siblings_and_nested_files_without_changing_document_bytes() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir(directory.path().join("docs")).unwrap();
        std::fs::write(directory.path().join("index.html"), "<h1>Index</h1>").unwrap();
        let body = b"<meta http-equiv=Content-Security-Policy content=\"default-src 'none'\"><h1>Chapter</h1>";
        std::fs::write(directory.path().join("chapter.html"), body).unwrap();
        std::fs::write(directory.path().join("docs/chapter.html"), body).unwrap();
        let file_system = TempFileSystem::new(directory.path());
        let scope = open_file_preview::execute(
            ReadFile {
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        directory
                            .path()
                            .join("index.html")
                            .to_str()
                            .unwrap()
                            .to_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap();
        assert_eq!(scope.initial_path().as_str(), "index.html");
        for path in ["chapter.html", "docs/chapter.html"] {
            let file = read_file_preview::execute(
                &ReadFilePreview {
                    scope: scope.clone(),
                    path: FilePreviewPath::parse(path.to_owned()).unwrap(),
                },
                &file_system,
            )
            .unwrap();
            assert_eq!(file.bytes, body);
            assert_eq!(file.content_type, "text/html");
        }
    }

    #[cfg(unix)]
    #[test]
    fn preview_rejects_symlinks_outside_its_canonical_directory() {
        let directory = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("index.html"), "<h1>Index</h1>").unwrap();
        std::fs::write(outside.path().join("private.html"), "private").unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("private.html"),
            directory.path().join("escape.html"),
        )
        .unwrap();
        let file_system = TempFileSystem::new(directory.path());
        let scope = open_file_preview::execute(
            ReadFile {
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        directory
                            .path()
                            .join("index.html")
                            .to_str()
                            .unwrap()
                            .to_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap();
        let error = read_file_preview::execute(
            &ReadFilePreview {
                scope,
                path: FilePreviewPath::parse("escape.html".to_owned()).unwrap(),
            },
            &file_system,
        )
        .unwrap_err();
        assert!(matches!(error, Error::OutsideDirectory));
    }
}
