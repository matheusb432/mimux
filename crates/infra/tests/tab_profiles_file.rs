use application::ports::TabProfilesRepo;
use infra::tab_profiles_file::{FileTabProfilesRepo, load, save};
use tempfile::tempdir;
use wire::{TabProfile, TabProfilesConfig};

fn work_config() -> TabProfilesConfig {
    TabProfilesConfig {
        active_profile: Some("work".into()),
        profiles: vec![TabProfile {
            name: "work".into(),
            tabs: vec!["proj-a".into()],
        }],
    }
}

#[test]
fn load_corrupt_file_returns_default() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("tab_profiles.toml");
    std::fs::write(&path, "not toml").unwrap();

    assert_eq!(load(&path), TabProfilesConfig::default());
}

#[test]
fn save_then_load_round_trips_pretty_toml() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("tab_profiles.toml");
    let config = work_config();

    save(&path, &config).unwrap();

    assert_eq!(load(&path), config);
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("active_profile = \"work\"\n"));
}

#[test]
fn repo_update_mutates_the_stored_value() {
    let dir = tempdir().unwrap();
    let repo = FileTabProfilesRepo {
        path: dir.path().join("tab_profiles.toml"),
    };
    save(&repo.path, &work_config()).unwrap();

    let got = repo
        .update(&mut |config| {
            config.profiles[0].tabs.push("proj-b".into());
        })
        .unwrap();

    assert_eq!(got.profiles[0].tabs, vec!["proj-a", "proj-b"]);
    assert_eq!(load(&repo.path).profiles[0].tabs, vec!["proj-a", "proj-b"]);
}
