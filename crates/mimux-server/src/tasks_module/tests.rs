use super::*;

fn machine(name: &str) -> MachineName {
    MachineName::try_new(name.to_owned()).unwrap()
}

#[test]
fn a_hermetic_server_keeps_pwf_beside_its_data() {
    let paths = TasksPaths::resolve(
        true,
        Path::new("/repo/.run/data"),
        Some("/home/u/.local/share/pwf/pwf.sqlite3".into()),
    );
    assert_eq!(
        paths.settings,
        TasksSettings::File("/repo/.run/data/pwf/config.toml".into())
    );
    assert_eq!(
        paths.legacy_database.as_deref(),
        Some(Path::new("/repo/.run/data/pwf/pwf.sqlite3"))
    );
}

#[test]
fn the_installed_server_takes_pwfs_settings_and_legacy_database() {
    let legacy_database = Path::new("/home/u/.local/share/pwf/pwf.sqlite3");
    let paths = TasksPaths::resolve(
        false,
        Path::new("/home/u/.local/share"),
        Some(legacy_database.to_path_buf()),
    );
    assert_eq!(paths.settings, TasksSettings::User);
    assert_eq!(paths.legacy_database.as_deref(), Some(legacy_database));
}

#[test]
fn the_fleet_names_this_box_and_its_joined_peers() {
    let fleet = fleet(&machine("tower"), [machine("gus"), machine("tower")]).unwrap();
    assert_eq!(fleet.box_name().as_ref(), "tower");
    assert_eq!(
        fleet
            .peers()
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<&str>>(),
        ["gus"]
    );
    assert!(!fleet.resolves_conflicts_first());
}
