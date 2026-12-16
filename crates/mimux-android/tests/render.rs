use std::path::PathBuf;

use mimux_android::{AppWindow, Language, Screen, Theme, ThemeSetting, UpdateStatus};
use slint::{ComponentHandle as _, PhysicalSize};

use crate::support::{
    Frame, SoftwareScreen,
    samples::{
        RELAY_NOT_RUNNING, RELAY_RUNNING, Sample, UPDATE_STATES_AFTER_OFFER, offered_update,
    },
};

/// The directory `just android render` names for this test to write its pictures into.
const RENDER_DIRECTORY_VARIABLE: &str = "MIMUX_ANDROID_RENDER_DIRECTORY";

const LANGUAGES: [(Language, &str); 2] = [
    (Language::English, "en"),
    (Language::BrazilianPortuguese, "pt-BR"),
];

const THEMES: [(ThemeSetting, &str); 5] = [
    (ThemeSetting::Mimux, "mimux"),
    (ThemeSetting::Clay, "clay"),
    (ThemeSetting::Paper, "paper"),
    (ThemeSetting::Nocturne, "nocturne"),
    (ThemeSetting::Fjord, "fjord"),
];

struct Renderer {
    screen: SoftwareScreen,
    window: AppWindow,
    directory: Option<PathBuf>,
}

impl Renderer {
    fn open() -> anyhow::Result<Self> {
        // A common phone screen: 1080 by 1920 pixels at 480 dpi, three to a logical pixel.
        let screen = SoftwareScreen::install(PhysicalSize::new(1080, 1920), 3.0)?;
        let window = AppWindow::new()?;
        window.show()?;
        let directory = std::env::var_os(RENDER_DIRECTORY_VARIABLE).map(PathBuf::from);
        Ok(Self {
            screen,
            window,
            directory,
        })
    }

    fn draw(&self, name: &str) -> anyhow::Result<Frame> {
        let frame = self.screen.draw();
        if let Some(directory) = &self.directory {
            frame.write_png(&directory.join(format!("{name}.png")))?;
        }
        Ok(frame)
    }
}

fn assert_all_differ(frames: &[(String, Frame)]) {
    for (index, (name, frame)) in frames.iter().enumerate() {
        for (other_name, other) in &frames[index + 1..] {
            assert!(frame != other, "{name} and {other_name} look the same");
        }
    }
}

#[test]
fn every_home_state_and_screen_draws_in_both_languages_and_one_state_in_every_theme() {
    let renderer = Renderer::open().unwrap();
    let window = &renderer.window;
    let mut frames = Vec::new();

    for (language, language_name) in LANGUAGES {
        language.select().unwrap();
        window.set_screen(Screen::Home);
        RELAY_RUNNING.show(window);
        for sample in Sample::ALL {
            sample.state().unwrap().show(window);
            let name = format!("home-{}-{language_name}", sample.slug());
            frames.push((name.clone(), renderer.draw(&name).unwrap()));
        }
        Sample::OneAsleep.state().unwrap().show(window);
        for (status, status_name) in RELAY_NOT_RUNNING {
            status.show(window);
            let name = format!("home-{status_name}-{language_name}");
            frames.push((name.clone(), renderer.draw(&name).unwrap()));
        }
        RELAY_RUNNING.show(window);
        let offered = [(UpdateStatus::Available as fn(_) -> _, "update-available")];
        for (state, state_name) in offered.into_iter().chain(UPDATE_STATES_AFTER_OFFER) {
            offered_update(state).unwrap().show(window);
            let name = format!("home-{state_name}-{language_name}");
            frames.push((name.clone(), renderer.draw(&name).unwrap()));
        }
        UpdateStatus::Current.show(window);
        for (screen, screen_name) in [
            (Screen::Editor, "editor"),
            (Screen::Settings, "settings"),
            (Screen::About, "about"),
        ] {
            window.set_screen(screen);
            let name = format!("{screen_name}-{language_name}");
            frames.push((name.clone(), renderer.draw(&name).unwrap()));
        }
    }

    assert_all_differ(&frames);

    Language::English.select().unwrap();
    window.set_screen(Screen::Home);
    Sample::OneAsleep.state().unwrap().show(window);
    let mut themes = Vec::new();
    for (setting, theme_name) in THEMES {
        window.global::<Theme>().set_setting(setting);
        let name = format!("theme-{theme_name}-{}", Sample::OneAsleep.slug());
        themes.push((name.clone(), renderer.draw(&name).unwrap()));
    }
    assert_all_differ(&themes);
}
