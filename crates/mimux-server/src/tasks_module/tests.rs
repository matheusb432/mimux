use super::*;

fn machine(name: &str) -> MachineName {
    MachineName::try_new(name.to_owned()).unwrap()
}

#[test]
fn a_hermetic_server_keeps_pwfs_settings_beside_its_data_and_the_installed_one_takes_pwfs() {
    assert_eq!(
        tasks_settings(true, Path::new("/repo/.run/data")),
        TasksSettings::File("/repo/.run/data/pwf/config.toml".into())
    );
    assert_eq!(
        tasks_settings(false, Path::new("/home/u/.local/share")),
        TasksSettings::User
    );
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
