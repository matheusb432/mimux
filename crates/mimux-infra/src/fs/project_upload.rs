use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use mimux_application::ports::{FileUploadStoreError, FileUploadStoreErrorKind};
use mimux_models::{
    ProjectPath, UploadFileName, project::upload_directory::ProjectUploadDirectory,
};

pub(super) fn prepare_directory(
    project: &ProjectPath,
    destination: &ProjectUploadDirectory,
) -> Result<PathBuf, FileUploadStoreError> {
    let requested = destination.resolve(project);
    let directory = if let Some(relative) = destination.relative_path() {
        create_project_directory(project.as_ref(), relative)
    } else {
        fs::create_dir_all(&requested).and_then(|()| dunce::canonicalize(&requested))
    }
    .map_err(|error| storage_error(&requested, &error))?;
    if destination.uses_mimux_directory(project) {
        let mimux = create_project_directory(project.as_ref(), Path::new(".mimux"))
            .map_err(|error| storage_error(&requested, &error))?;
        ensure_ignore_file(&mimux)
            .map_err(|error| storage_error(&mimux.join(".gitignore"), &error))?;
    }
    Ok(directory)
}

fn create_project_directory(project: &Path, relative: &Path) -> io::Result<PathBuf> {
    let root = dunce::canonicalize(project)?;
    let mut directory = root.clone();
    for component in relative.components() {
        directory.push(component);
        match dunce::canonicalize(&directory) {
            Ok(canonical) => directory = canonical,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match fs::create_dir(&directory) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
                directory = dunce::canonicalize(&directory)?;
            }
            Err(error) => return Err(error),
        }
        if !directory.starts_with(&root) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "relative upload directory escapes the project",
            ));
        }
    }
    if !directory.is_dir() {
        return Err(io::Error::from(io::ErrorKind::NotADirectory));
    }
    Ok(directory)
}

fn ensure_ignore_file(directory: &Path) -> io::Result<()> {
    const IGNORE_BYTES_MAX: u64 = 65_536;
    let ignore = directory.join(".gitignore");
    if fs::symlink_metadata(&ignore).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "upload ignore file must not be a symbolic link",
        ));
    }
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(ignore)?;
    for attempt in 0..20 {
        match file.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if attempt < 19 => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(error) => return Err(io::Error::other(error)),
        }
    }
    let mut contents = String::new();
    Read::by_ref(&mut file)
        .take(IGNORE_BYTES_MAX + 1)
        .read_to_string(&mut contents)?;
    if contents.len() > usize::try_from(IGNORE_BYTES_MAX).unwrap_or(usize::MAX) {
        return Err(io::Error::other(
            "upload ignore file exceeds the size limit",
        ));
    }
    if contents
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty() && !line.starts_with('#'))
        != Some("*")
    {
        file.seek(SeekFrom::End(0))?;
        if !contents.is_empty() && !contents.ends_with('\n') {
            file.write_all(b"\n")?;
        }
        file.write_all(b"*\n")?;
    }
    Ok(())
}

pub(super) fn write_unique(
    directory: &Path,
    file_name: &UploadFileName,
    bytes: &[u8],
) -> Result<PathBuf, FileUploadStoreError> {
    let mut temporary = tempfile::Builder::new()
        .prefix(".mimux-upload-")
        .tempfile_in(directory)
        .map_err(|error| storage_error(directory, &error))?;
    temporary
        .write_all(bytes)
        .map_err(|error| storage_error(directory, &error))?;
    for number in 0..1000 {
        let target = directory.join(file_name.numbered(number));
        match temporary.persist_noclobber(&target) {
            Ok(_) => return Ok(target),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                temporary = error.file;
            }
            Err(error) => return Err(storage_error(&target, &error.error)),
        }
    }
    Err(FileUploadStoreError::new(
        FileUploadStoreErrorKind::AlreadyExists,
        directory.join(file_name.as_str()),
        "no available upload filename within the collision limit",
    ))
}

fn storage_error(path: &Path, error: &io::Error) -> FileUploadStoreError {
    let kind = match error.kind() {
        io::ErrorKind::NotFound => FileUploadStoreErrorKind::NotFound,
        io::ErrorKind::NotADirectory => FileUploadStoreErrorKind::NotDirectory,
        io::ErrorKind::PermissionDenied => FileUploadStoreErrorKind::PermissionDenied,
        io::ErrorKind::AlreadyExists => FileUploadStoreErrorKind::AlreadyExists,
        _ => FileUploadStoreErrorKind::Unexpected,
    };
    FileUploadStoreError::new(kind, path, error.to_string())
}

#[cfg(test)]
mod tests {
    use mimux_application::ports::FileUploadStore;
    use mimux_models::project::upload_directory::ProjectUploadDirectoryKind;

    use super::*;
    use crate::fs::LocalFileSystem;

    #[test]
    fn project_upload_preserves_existing_ignore_text_and_leaves_custom_rules_alone() {
        let project = tempfile::tempdir().unwrap();
        let root = ProjectPath::try_new(project.path().to_path_buf()).unwrap();
        fs::create_dir(project.path().join(".mimux")).unwrap();
        let ignore = project.path().join(".mimux/.gitignore");
        fs::write(&ignore, "# local rules\n!keep.txt").unwrap();
        for _ in 0..2 {
            LocalFileSystem
                .prepare_project_directory(&root, &ProjectUploadDirectory::default())
                .unwrap();
        }
        assert_eq!(
            fs::read_to_string(ignore).unwrap(),
            "# local rules\n!keep.txt\n*\n"
        );
        let custom = ProjectUploadDirectory::try_new(
            ProjectUploadDirectoryKind::Relative,
            "assets/inbox".to_owned(),
        )
        .unwrap();
        let folder = LocalFileSystem
            .prepare_project_directory(&root, &custom)
            .unwrap();
        assert!(folder.is_dir());
        assert!(!folder.join(".gitignore").exists());
    }

    #[cfg(unix)]
    #[test]
    fn relative_upload_rejects_a_symlink_escape_before_creating_external_directories() {
        let project = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), project.path().join(".mimux")).unwrap();
        let root = ProjectPath::try_new(project.path().to_path_buf()).unwrap();
        let error = LocalFileSystem
            .prepare_project_directory(&root, &ProjectUploadDirectory::default())
            .unwrap_err();
        assert_eq!(error.kind, FileUploadStoreErrorKind::PermissionDenied);
        assert!(!outside.path().join("uploaded").exists());
    }
}
