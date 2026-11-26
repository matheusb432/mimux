use std::collections::HashMap;

use mimux_models::{
    ghostty::{
        FontFamily,
        config::{
            TerminalColor, ThemeSelection, WindowPaddingBalance,
            keybind::{KeybindAction, KeybindDirective},
        },
    },
    rgb_color::RgbColor,
};

use super::*;

const ROOT: &str = "/config/ghostty/config";
const USER_THEMES: &str = "/config/ghostty/themes";
const BUNDLED_THEMES: &str = "/usr/share/ghostty/themes";

/// Invented files keyed by absolute path; `None` marks a path that fails to read.
#[derive(Default)]
struct Files(HashMap<PathBuf, Option<String>>);

impl Files {
    fn with(mut self, path: &str, text: &str) -> Self {
        self.0.insert(PathBuf::from(path), Some(text.to_owned()));
        self
    }

    fn unreadable(mut self, path: &str) -> Self {
        self.0.insert(PathBuf::from(path), None);
        self
    }

    fn load(&self) -> GhosttyConfigLoad {
        self.load_with(&sources(ColorScheme::Light))
    }

    fn load_with(&self, sources: &GhosttyConfigSources) -> GhosttyConfigLoad {
        load(sources, |path| match self.0.get(path) {
            Some(Some(text)) => Ok(text.clone()),
            Some(None) => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
            None => Err(io::Error::from(io::ErrorKind::NotFound)),
        })
    }
}

fn sources(color_scheme: ColorScheme) -> GhosttyConfigSources {
    GhosttyConfigSources {
        default_files: vec![ROOT.into(), "/config/ghostty/config.ghostty".into()],
        config_files: Vec::new(),
        theme_directories: vec![USER_THEMES.into(), BUNDLED_THEMES.into()],
        home_directory: Some("/home/user".into()),
        color_scheme,
    }
}

fn location(file: &str, line: usize) -> GhosttyConfigLocation {
    GhosttyConfigLocation {
        file: file.into(),
        line,
    }
}

fn diagnostic(
    location: Option<GhosttyConfigLocation>,
    problem: GhosttyConfigProblem,
) -> GhosttyConfigDiagnostic {
    GhosttyConfigDiagnostic { location, problem }
}

fn paths(paths: &[&str]) -> Vec<PathBuf> {
    paths.iter().map(PathBuf::from).collect()
}

fn shader_paths(config: &GhosttyConfig) -> Vec<&Path> {
    config
        .custom_shaders
        .iter()
        .map(|shader| shader.path.as_ref())
        .collect()
}

#[test]
fn a_configuration_directory_supplies_ghostty_default_files_and_theme_directories() {
    assert_eq!(
        GhosttyConfigSources::in_config_directory(
            Path::new("/config/ghostty"),
            Some(Path::new("/usr/share/ghostty")),
            Some("/home/user".into()),
            ColorScheme::Dark,
        ),
        sources(ColorScheme::Dark)
    );
    assert_eq!(
        GhosttyConfigSources::in_config_directory(
            Path::new("/config/ghostty"),
            None,
            None,
            ColorScheme::Light,
        )
        .theme_directories,
        paths(&[USER_THEMES])
    );
}

#[test]
fn default_files_load_in_order_and_missing_ones_are_skipped() {
    let both = Files::default()
        .with(ROOT, "font-size = 10\nbackground = #111111")
        .with("/config/ghostty/config.ghostty", "font-size = 11")
        .load();
    assert_eq!(both.config.font_size.points(), 11.0);
    assert_eq!(both.config.background, RgbColor::from_rgb(0x11, 0x11, 0x11));
    assert_eq!(both.files, paths(&[ROOT, "/config/ghostty/config.ghostty"]));
    assert_eq!(both.absent_files, paths(&[]));
    assert_eq!(both.diagnostics, []);

    let none = Files::default().load();
    assert_eq!(none.config, GhosttyConfig::default());
    assert_eq!(none.diagnostics, []);
    assert_eq!(
        none.absent_files,
        paths(&[ROOT, "/config/ghostty/config.ghostty"]),
        "creating a default file changes the configuration"
    );

    let unreadable = Files::default().unreadable(ROOT).load();
    assert!(matches!(
        unreadable.diagnostics.as_slice(),
        [GhosttyConfigDiagnostic {
            location: None,
            problem: GhosttyConfigProblem::FileUnreadable { .. },
        }]
    ));
}

#[test]
fn includes_load_after_the_including_file_relative_to_it() {
    let loaded = Files::default()
        .with(
            ROOT,
            "config-file = parts/fonts\nfont-size = 10\nconfig-file = ?missing\nconfig-file = ~/extra",
        )
        .with(
            "/config/ghostty/parts/fonts",
            "font-size = 14\nconfig-file = ../colors\n",
        )
        .with("/home/user/extra", "font-family = Iosevka Term")
        .with("/config/ghostty/colors", "font-size = 15\nbackground = #222")
        .load();
    assert_eq!(loaded.config.font_size.points(), 15.0);
    assert_eq!(
        loaded.config.font_family.regular,
        [FontFamily::try_new("Iosevka Term".to_owned()).unwrap()]
    );
    assert_eq!(
        loaded.files,
        paths(&[
            ROOT,
            "/config/ghostty/parts/fonts",
            "/home/user/extra",
            "/config/ghostty/colors",
        ])
    );
    assert_eq!(
        loaded.absent_files,
        paths(&["/config/ghostty/config.ghostty", "/config/ghostty/missing"])
    );
    assert_eq!(loaded.diagnostics, []);
}

#[test]
fn config_files_load_after_the_default_files_includes_and_before_theirs() {
    const CHOICES: &str = "/state/mimux/choices";
    let files = Files::default()
        .with(ROOT, "config-file = ?shaders\nfont-size = 10")
        .with(
            "/config/ghostty/shaders",
            "custom-shader = /shaders/glow.glsl\nconfig-file = late\n",
        )
        .with("/config/ghostty/late", "font-size = 14")
        .with(
            CHOICES,
            "font-size = 12\ncustom-shader =\ncustom-shader = /shaders/trail.glsl",
        );
    let loaded = files.load_with(&GhosttyConfigSources {
        config_files: paths(&[CHOICES, "/state/mimux/missing"]),
        ..sources(ColorScheme::Light)
    });

    // The choices replace the shader list the user's include set, and the file that include
    // names loads after them, as with Ghostty's `--config-file`.
    assert_eq!(
        shader_paths(&loaded.config),
        [Path::new("/shaders/trail.glsl")]
    );
    assert_eq!(loaded.config.font_size.points(), 14.0);
    assert_eq!(
        loaded.files,
        paths(&[
            ROOT,
            "/config/ghostty/shaders",
            CHOICES,
            "/config/ghostty/late"
        ])
    );
    assert!(
        loaded
            .absent_files
            .contains(&PathBuf::from("/state/mimux/missing"))
    );
    assert_eq!(loaded.diagnostics, []);
}

#[test]
fn include_failures_point_at_the_directive_and_loading_continues() {
    let loaded = Files::default()
        .with(
            ROOT,
            "config-file = absent\nconfig-file = locked\nconfig-file\nconfig-file = ~/x\nfont-size = 13",
        )
        .unreadable("/config/ghostty/locked")
        .load_with(&GhosttyConfigSources {
            home_directory: None,
            ..sources(ColorScheme::Light)
        });
    assert_eq!(loaded.config.font_size.points(), 13.0);
    let problems: Vec<_> = loaded
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.location.clone(), diagnostic.problem.clone()))
        .collect();
    assert!(matches!(
        problems.as_slice(),
        [
            (Some(_), GhosttyConfigProblem::MissingValue { .. }),
            (Some(_), GhosttyConfigProblem::InvalidValue { .. }),
            (Some(_), GhosttyConfigProblem::FileUnreadable { .. }),
            (Some(_), GhosttyConfigProblem::FileUnreadable { .. }),
        ]
    ));
    assert_eq!(problems[0].0, Some(location(ROOT, 3)));
    assert_eq!(problems[1].0, Some(location(ROOT, 4)));
    assert_eq!(problems[2].0, Some(location(ROOT, 1)));
    assert_eq!(problems[3].0, Some(location(ROOT, 2)));
}

#[test]
fn an_empty_include_drops_includes_not_yet_loaded() {
    let loaded = Files::default()
        .with(ROOT, "config-file = a\nconfig-file =\nconfig-file = b")
        .with("/config/ghostty/a", "font-size = 20")
        .with("/config/ghostty/b", "font-size = 21")
        .load();
    assert_eq!(loaded.config.font_size.points(), 21.0);
    assert_eq!(loaded.files, paths(&[ROOT, "/config/ghostty/b"]));
}

#[test]
fn repeated_includes_load_once_like_ghostty_cycle_detection() {
    let loaded = Files::default()
        .with(ROOT, "config-file = a\nfont-size = 10")
        .with("/config/ghostty/a", "config-file = config\nfont-size = 11")
        .load();
    assert_eq!(
        loaded.files,
        paths(&[ROOT, "/config/ghostty/a", ROOT]),
        "Ghostty does not track default files, so one include of them loads"
    );
    assert_eq!(loaded.config.font_size.points(), 10.0);
    assert_eq!(
        loaded.diagnostics,
        [diagnostic(
            Some(location(ROOT, 1)),
            GhosttyConfigProblem::IncludeRepeated {
                file: "/config/ghostty/a".into()
            }
        )]
    );
}

#[test]
fn include_depth_and_file_count_are_bounded() {
    let mut files = Files::default().with(ROOT, "config-file = 1");
    for depth in 1..=INCLUDE_DEPTH_MAX + 2 {
        files = files.with(
            &format!("/config/ghostty/{depth}"),
            &format!("config-file = {}", depth + 1),
        );
    }
    let deep = files.load();
    assert_eq!(deep.files.len(), INCLUDE_DEPTH_MAX + 1);
    assert_eq!(
        deep.diagnostics,
        [diagnostic(
            Some(location(&format!("/config/ghostty/{INCLUDE_DEPTH_MAX}"), 1)),
            GhosttyConfigProblem::IncludeTooDeep {
                file: format!("/config/ghostty/{}", INCLUDE_DEPTH_MAX + 1).into()
            }
        )]
    );

    let root = (0..CONFIG_FILES_MAX + 10)
        .map(|index| format!("config-file = {index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut files = Files::default();
    for index in 0..CONFIG_FILES_MAX + 10 {
        files = files.with(&format!("/config/ghostty/{index}"), "");
    }
    let wide = files.with(ROOT, &root).load();
    assert_eq!(wide.files.len(), CONFIG_FILES_MAX);
    assert!(matches!(
        wide.diagnostics.as_slice(),
        [GhosttyConfigDiagnostic {
            problem: GhosttyConfigProblem::FileLimit { .. },
            ..
        }]
    ));
}

#[test]
fn diagnostics_name_file_and_line_while_parsing_continues() {
    let long_line = format!("font-family = {}", "a".repeat(5000));
    let text = format!(
        "window-decoration = none\nfont-size = huge\n{long_line}\ncursor-style\nfont-size = 9\nbackground = #zzzzzz\nwindow-decoraton = none"
    );
    let loaded = Files::default().with(ROOT, &text).load();
    assert_eq!(loaded.config.font_size.points(), 9.0);
    assert_eq!(
        loaded.diagnostics,
        [
            diagnostic(Some(location(ROOT, 3)), GhosttyConfigProblem::LineTooLong),
            diagnostic(
                Some(location(ROOT, 1)),
                GhosttyConfigProblem::IgnoredKey {
                    key: "window-decoration".to_owned()
                }
            ),
            diagnostic(
                Some(location(ROOT, 2)),
                GhosttyConfigProblem::InvalidValue {
                    key: "font-size".to_owned(),
                    value: "huge".to_owned(),
                    reason: "expected a number".to_owned(),
                }
            ),
            diagnostic(
                Some(location(ROOT, 4)),
                GhosttyConfigProblem::MissingValue {
                    key: "cursor-style".to_owned()
                }
            ),
            diagnostic(
                Some(location(ROOT, 6)),
                GhosttyConfigProblem::InvalidValue {
                    key: "background".to_owned(),
                    value: "#zzzzzz".to_owned(),
                    reason: "expected `#rrggbb`, `#rgb`, `rgb:r/g/b`, or an X11 color name"
                        .to_owned(),
                }
            ),
            diagnostic(
                Some(location(ROOT, 7)),
                GhosttyConfigProblem::UnknownKey {
                    key: "window-decoraton".to_owned()
                }
            ),
        ]
    );
    assert_eq!(
        loaded.diagnostics[1].to_string(),
        "/config/ghostty/config:1: `window-decoration` is a Ghostty setting Mimux does not apply"
    );
    assert_eq!(
        loaded.diagnostics[5].to_string(),
        "/config/ghostty/config:7: `window-decoraton` is not a Ghostty 1.4.0 setting"
    );
    let severities: Vec<_> = loaded
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.problem.severity())
        .collect();
    assert_eq!(
        severities,
        [
            GhosttyConfigSeverity::Warning,
            GhosttyConfigSeverity::Info,
            GhosttyConfigSeverity::Warning,
            GhosttyConfigSeverity::Warning,
            GhosttyConfigSeverity::Warning,
            GhosttyConfigSeverity::Warning,
        ]
    );
}

#[test]
fn themes_apply_beneath_user_settings_and_follow_the_color_scheme() {
    let files = Files::default()
        .with(
            ROOT,
            "background = #010101\ntheme = light:Dawn,dark:Dusk\npalette = 1=#ff0000",
        )
        .with(
            &format!("{USER_THEMES}/Dawn"),
            "background = #eeeeee\nforeground = #111111\npalette = 1=#00ff00\npalette = 2=#0000ff\ncustom-shader = shaders/dawn.glsl",
        )
        .with(
            &format!("{BUNDLED_THEMES}/Dusk"),
            "foreground = #dddddd\ncursor-color = #ff00ff\ntheme = Other\nconfig-file = more",
        );

    let light = files.load_with(&sources(ColorScheme::Light));
    assert_eq!(light.config.background, RgbColor::from_rgb(1, 1, 1));
    assert_eq!(
        light.config.foreground,
        RgbColor::from_rgb(0x11, 0x11, 0x11)
    );
    assert_eq!(
        light.config.palette.get(1),
        Some(RgbColor::from_rgb(255, 0, 0))
    );
    assert_eq!(
        light.config.palette.get(2),
        Some(RgbColor::from_rgb(0, 0, 255))
    );
    assert_eq!(
        shader_paths(&light.config),
        [Path::new("/config/ghostty/shaders/dawn.glsl")]
    );
    assert!(
        light
            .config
            .theme
            .as_ref()
            .is_some_and(ThemeSelection::follows_scheme)
    );
    assert_eq!(light.files, paths(&[ROOT, "/config/ghostty/themes/Dawn"]));
    assert_eq!(light.diagnostics, []);

    let dark = files.load_with(&sources(ColorScheme::Dark));
    assert_eq!(dark.config.foreground, RgbColor::from_rgb(0xdd, 0xdd, 0xdd));
    assert_eq!(
        dark.config.cursor_color,
        Some(TerminalColor::Rgb(RgbColor::from_rgb(255, 0, 255)))
    );
    assert_eq!(dark.config.palette.get(2), None);
    assert_eq!(dark.files, paths(&[ROOT, "/usr/share/ghostty/themes/Dusk"]));
    assert!(
        dark.absent_files
            .contains(&PathBuf::from(format!("{USER_THEMES}/Dusk"))),
        "a user theme of the same name would take the bundled theme's place"
    );
    let theme_file = "/usr/share/ghostty/themes/Dusk";
    assert_eq!(
        dark.diagnostics,
        [
            diagnostic(
                Some(location(theme_file, 3)),
                GhosttyConfigProblem::IgnoredInTheme {
                    key: "theme".to_owned()
                }
            ),
            diagnostic(
                Some(location(theme_file, 4)),
                GhosttyConfigProblem::IgnoredInTheme {
                    key: "config-file".to_owned()
                }
            ),
        ]
    );
}

#[test]
fn theme_lookup_reports_missing_invalid_and_unreadable_themes() {
    let missing = Files::default().with(ROOT, "theme = Nowhere").load();
    assert_eq!(
        missing.diagnostics,
        [diagnostic(
            None,
            GhosttyConfigProblem::ThemeNotFound {
                name: "Nowhere".to_owned(),
                searched: paths(&[
                    "/config/ghostty/themes/Nowhere",
                    "/usr/share/ghostty/themes/Nowhere"
                ]),
            }
        )]
    );
    assert_eq!(
        missing.diagnostics[0].to_string(),
        "theme `Nowhere` is not in `/config/ghostty/themes/Nowhere`, `/usr/share/ghostty/themes/Nowhere`"
    );

    let nested = Files::default()
        .with(ROOT, "theme = sub/Dawn")
        .with("/config/ghostty/themes/sub/Dawn", "background = #000000")
        .load();
    assert!(matches!(
        nested.diagnostics.as_slice(),
        [GhosttyConfigDiagnostic {
            problem: GhosttyConfigProblem::ThemeNameInvalid { .. },
            ..
        }]
    ));

    let locked = Files::default()
        .with(ROOT, "theme = Locked")
        .unreadable("/config/ghostty/themes/Locked")
        .with("/usr/share/ghostty/themes/Locked", "background = #000000")
        .load();
    assert_eq!(
        locked.config.background,
        GhosttyConfig::default().background
    );
    assert!(matches!(
        locked.diagnostics.as_slice(),
        [GhosttyConfigDiagnostic {
            problem: GhosttyConfigProblem::ThemeUnreadable { .. },
            ..
        }]
    ));

    let absolute = Files::default()
        .with(ROOT, "theme = /elsewhere/mine")
        .with("/elsewhere/mine", "foreground = #123456")
        .load();
    assert_eq!(
        absolute.config.foreground,
        RgbColor::from_rgb(0x12, 0x34, 0x56)
    );
}

#[test]
fn themes_under_the_home_directory_expand_to_it() {
    let files = Files::default()
        .with(ROOT, "theme = light:~/themes/day, dark:\"~/themes/night\"")
        .with("/home/user/themes/day", "foreground = #111111")
        .with("/home/user/themes/night", "foreground = #222222");
    let light = files.load();
    assert_eq!(light.diagnostics, []);
    assert_eq!(
        light.config.foreground,
        RgbColor::from_rgb(0x11, 0x11, 0x11)
    );
    assert!(
        light
            .files
            .contains(&PathBuf::from("/home/user/themes/day"))
    );
    let dark = files.load_with(&sources(ColorScheme::Dark));
    assert_eq!(dark.config.foreground, RgbColor::from_rgb(0x22, 0x22, 0x22));

    let missing = Files::default().with(ROOT, "theme = ~/themes/gone").load();
    assert!(matches!(
        missing.diagnostics.as_slice(),
        [GhosttyConfigDiagnostic {
            problem: GhosttyConfigProblem::ThemeUnreadable { file, .. },
            ..
        }] if file == Path::new("/home/user/themes/gone")
    ));

    let homeless = Files::default()
        .with(ROOT, "theme = ~/themes/day")
        .with("/home/user/themes/day", "foreground = #111111")
        .load_with(&GhosttyConfigSources {
            home_directory: None,
            ..sources(ColorScheme::Light)
        });
    assert_eq!(
        homeless.diagnostics,
        [diagnostic(
            None,
            GhosttyConfigProblem::ThemeNameInvalid {
                name: "~/themes/day".to_owned(),
            }
        )]
    );
    for name in ["~user/day", "~"] {
        let unexpanded = Files::default()
            .with(ROOT, &format!("theme = {name}"))
            .load();
        assert!(
            !unexpanded
                .files
                .iter()
                .chain(&unexpanded.absent_files)
                .any(|file| file.starts_with("/home/user")),
            "{name}"
        );
    }
}

#[test]
fn styled_font_families_inherit_the_regular_families() {
    let loaded = Files::default()
        .with(
            ROOT,
            "font-family = Iosevka Term\nfont-family = Symbols Nerd Font\nfont-family-italic = Victor Mono",
        )
        .load();
    let family = |name: &str| FontFamily::try_new(name.to_owned()).unwrap();
    let regular = vec![family("Iosevka Term"), family("Symbols Nerd Font")];
    assert_eq!(loaded.config.font_family.bold, regular);
    assert_eq!(loaded.config.font_family.bold_italic, regular);
    assert_eq!(loaded.config.font_family.italic, [family("Victor Mono")]);
}

#[test]
fn a_representative_configuration_decodes_every_supported_key() -> Result<(), String> {
    let loaded = Files::default()
        .with(
            ROOT,
            "\u{feff}# invented fixture\r\nfont-family = \"Fira Code\"\r\nfont-size = 13.5\nfont-feature = -calt\ncursor-style = bar\ncursor-style-blink = true\nkeybind = ctrl+shift+t=new_tab\nkeybind = ctrl+a>c=text:\\x01c\nkeybind = ctrl+shift+v=unbind\nselection-background = #334455\ncopy-on-select = false\ncustom-shader = /shaders/glow.glsl\ncustom-shader-animation = false\nbackground-opacity = 0.9\nwindow-padding-x = 4\nwindow-padding-balance = true\n",
        )
        .load();
    assert_eq!(loaded.diagnostics, []);
    let config = loaded.config;
    assert_eq!(config.font_size.points(), 13.5);
    assert_eq!(config.keybinds.len(), 3);
    let KeybindDirective::Bind(prefix) = &config.keybinds[1] else {
        return Err(format!("expected a binding, not {:?}", config.keybinds[1]));
    };
    assert_eq!(prefix.sequence().len(), 2);
    assert_eq!(prefix.action(), &KeybindAction::Text(b"\x01c".to_vec()));
    assert_eq!(shader_paths(&config), [Path::new("/shaders/glow.glsl")]);
    assert_eq!(
        config.window_padding_balance,
        WindowPaddingBalance::TopLimited
    );
    Ok(())
}

/// Generated configurations exercise the decoder's slicing and recovery on mixed-width text.
#[test]
fn generated_configurations_never_panic_and_locate_every_entry_diagnostic() {
    const TOKENS: &[&str] = &[
        "keybind",
        "palette",
        "theme",
        "font-feature",
        "custom-shader",
        "config-file",
        "font-size",
        "background",
        "=",
        "==",
        "+",
        ">",
        ":",
        "/",
        ",",
        "\"",
        "?",
        "~/",
        "\\x",
        "\\u{",
        "}",
        "ctrl",
        "a",
        "é",
        "→",
        "😀",
        "0x",
        "1",
        " ",
        "\t",
        "light:",
        "dark:",
        "#",
        "text:",
        "chain",
        "global:",
        "clear",
        "on",
        "-calt",
        "\r",
    ];
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = |bound: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % u64::try_from(bound).unwrap()).unwrap()
    };
    for _ in 0..300 {
        let mut text = String::new();
        for _ in 0..next(12) {
            for _ in 0..next(10) {
                text.push_str(TOKENS[next(TOKENS.len())]);
            }
            text.push('\n');
        }
        let loaded = Files::default().with(ROOT, &text).load();
        for diagnostic in &loaded.diagnostics {
            let entry_problem = matches!(
                diagnostic.problem,
                GhosttyConfigProblem::IgnoredKey { .. }
                    | GhosttyConfigProblem::UnknownKey { .. }
                    | GhosttyConfigProblem::MissingValue { .. }
                    | GhosttyConfigProblem::InvalidValue { .. }
            );
            if entry_problem {
                assert!(diagnostic.location.is_some(), "{text:?}: {diagnostic}");
            }
        }
    }
}

#[test]
fn theme_swatches_take_the_themes_colors_and_defaults_for_the_rest() {
    let swatch = theme_swatch(
        "# Invented Dusk\npalette = 1=#c0392b\npalette = 4 = #2c3e50\nbackground = 101820\n\
         theme = Other\nconfig-file = elsewhere\nfont-size = nonsense\n",
    );
    assert_eq!(swatch.background, RgbColor::from_rgb(0x10, 0x18, 0x20));
    assert_eq!(swatch.foreground, GhosttyConfig::default().foreground);
    assert_eq!(
        swatch.accents,
        [
            Some(RgbColor::from_rgb(0xc0, 0x39, 0x2b)),
            None,
            None,
            Some(RgbColor::from_rgb(0x2c, 0x3e, 0x50)),
            None,
            None,
        ]
    );
}

#[test]
fn a_chosen_theme_reads_back_whatever_its_name_holds() {
    use mimux_models::ghostty::{Appearance, DesktopWindow, Theme, WindowAppearance};

    for name in [
        "Dracula",
        "Mocha, tweaked",
        "light:Dawn",
        "a=b",
        "\"Quoted\"",
        "back\\slash \"and\" quote",
        " Padded ",
    ] {
        let theme = Theme::try_new(name.to_owned()).unwrap();
        let appearance = Appearance {
            main: WindowAppearance {
                theme: Some(theme.clone()),
                ..WindowAppearance::default()
            },
            ..Appearance::default()
        };
        let text = crate::ghostty::appearance_config_text(&appearance, DesktopWindow::Main);

        let loaded = Files::default().with(ROOT, &text).load();

        assert_eq!(
            loaded.config.theme,
            Some(ThemeSelection {
                light: theme.clone(),
                dark: theme,
            }),
            "{text:?}"
        );
    }
}
