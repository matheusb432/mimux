use mimux_android::{LoadThemeSettingError, ThemeSetting, ThemeSettingFile};

#[test]
fn the_theme_setting_follows_the_phone_until_one_is_kept() {
    let directory = tempfile::tempdir().unwrap();
    let file = ThemeSettingFile::in_directory(directory.path());
    assert_eq!(file.load().unwrap(), ThemeSetting::FollowPhone);

    file.save(ThemeSetting::Fjord).unwrap();
    file.save(ThemeSetting::Clay).unwrap();
    let reopened = ThemeSettingFile::in_directory(directory.path());
    assert_eq!(reopened.load().unwrap(), ThemeSetting::Clay);
}

#[test]
fn a_theme_setting_file_that_names_no_setting_fails_to_load() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("theme"), "sepia").unwrap();
    let error = ThemeSettingFile::in_directory(directory.path())
        .load()
        .unwrap_err();
    assert!(matches!(error, LoadThemeSettingError::Unknown(text) if text == "sepia"));
}
