use super::*;

fn machine(name: &str) -> MachineName {
    MachineName::try_new(name.to_owned()).unwrap()
}

#[test]
fn a_hermetic_server_keeps_pwf_beside_its_data_and_ignores_pwf_variables() {
    let paths = TasksPaths::resolve(
        true,
        Path::new("/repo/.run/data"),
        Some("/run/user/1000/pwf".into()),
        "/run/user/1000/pwf".into(),
        Some("/home/u/.local/share/pwf/pwf.sqlite3".into()),
    );
    assert_eq!(paths.runtime, Path::new("/repo/.run/data/pwf/runtime"));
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
fn the_installed_server_takes_pwfs_socket_and_settings() {
    for (variable, runtime) in [
        (Some("/srv/pwf"), "/srv/pwf"),
        (Some("relative"), "/run/user/1000/pwf"),
        (None, "/run/user/1000/pwf"),
    ] {
        let paths = TasksPaths::resolve(
            false,
            Path::new("/home/u/.local/share"),
            variable.map(PathBuf::from),
            "/run/user/1000/pwf".into(),
            Some("/home/u/.local/share/pwf/pwf.sqlite3".into()),
        );
        assert_eq!(paths.runtime, Path::new(runtime));
        assert_eq!(paths.settings, TasksSettings::User);
    }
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
