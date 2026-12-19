//! A blank migrated database per suite run. Test processes copy it before making changes.

use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn prepare(path: &Path) {
    if !path.exists()
        && let Some(directory) = std::env::var_os("MIMUX_TEST_DATABASE_DIRECTORY")
    {
        let directory = PathBuf::from(directory);
        let template = directory.join("blank.db");
        if !template.exists() {
            // Concurrent starters can publish the same schema. Readers need a fully closed file.
            let staging = tempfile::NamedTempFile::new_in(&directory).unwrap();
            migrate(staging.path().to_owned());
            staging.persist(&template).unwrap();
        }
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(template, path).unwrap();
        return;
    }
    migrate(path.to_owned());
}

fn migrate(path: PathBuf) {
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
                mimux_infra::db::migrate_database(&path, &pool)
                    .await
                    .unwrap();
                pool.close().await;
            });
    })
    .join()
    .unwrap();
}
