use mimux_android::{ComputerListFile, LoadComputerListError};

const ONE_COMPUTER: &str = r#"
[[computers]]
name = "desk"
mac = "02:00:00:00:00:0a"
home_gateway_mac = "02:00:00:00:00:01"
addresses = ["192.168.1.10"]
"#;

#[test]
fn a_phone_without_a_list_file_has_no_list_and_one_with_it_has_its_computers() {
    let directory = tempfile::tempdir().unwrap();
    let file = ComputerListFile::in_directory(directory.path());
    assert!(file.load().unwrap().is_none());

    std::fs::write(
        directory.path().join(ComputerListFile::FILE_NAME),
        ONE_COMPUTER,
    )
    .unwrap();
    let list = file.load().unwrap().unwrap();
    assert_eq!(list.computers().len(), 1);
    assert_eq!(list.computers()[0].name.as_str(), "desk");
}

#[test]
fn a_list_file_that_does_not_parse_fails_to_load() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join(ComputerListFile::FILE_NAME),
        "[[computers]]\nname = \"desk\"\n",
    )
    .unwrap();
    let error = ComputerListFile::in_directory(directory.path())
        .load()
        .unwrap_err();
    assert!(
        matches!(error, LoadComputerListError::Invalid(_)),
        "{error}"
    );
}

#[test]
fn reimport_updates_matching_names_but_keeps_local_choices_and_other_computers() {
    use mimux_android::AppWindow;
    use mimux_models::phone_computer_list::PhoneComputerKind;

    i_slint_backend_testing::init_no_event_loop();
    let window = AppWindow::new().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let file = ComputerListFile::in_directory(directory.path());
    let local = format!(
        "page_origins = [\"https://desk.example.test\"]\n{ONE_COMPUTER}kind = \"laptop\"\n{}",
        ONE_COMPUTER.replace("desk", "lab")
    );
    std::fs::write(file.path(), local).unwrap();
    ComputerListFile::connect_editor(&window, Some(file.clone()), || {});
    window.invoke_edit_requested("".into());
    let incoming = format!(
        "page_origins = [\"https://studio.example.test\"]\n{}",
        ONE_COMPUTER.replace("192.168.1.10", "desk.local")
    );
    window.invoke_scanned(incoming.into());
    window.invoke_save_requested(false);

    let saved = file.load().unwrap().unwrap();
    assert_eq!(saved.computers().len(), 2);
    let desk = &saved.computers()[0];
    let lab = &saved.computers()[1];
    assert_eq!(desk.kind, PhoneComputerKind::Laptop);
    assert_eq!(desk.addresses.as_slice()[0].as_str(), "desk.local");
    assert_eq!(lab.name.as_str(), "lab");
    assert_eq!(saved.page_origins().unwrap().len(), 2);
}
