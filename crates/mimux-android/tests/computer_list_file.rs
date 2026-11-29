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
