use std::path::PathBuf;

use mimux_android::{AppWindow, Language, Palette, Screen};
use slint::{ComponentHandle as _, PhysicalSize, Rgb8Pixel};

use crate::support::SoftwareScreen;

/// The directory `just android render` names for this test to write its pictures into.
const RENDER_DIRECTORY_VARIABLE: &str = "MIMUX_ANDROID_RENDER_DIRECTORY";

#[test]
fn every_screen_draws_in_both_languages_with_the_software_renderer() {
    // The home phone's screen: 1080 by 1920 pixels at 480 dpi, three to a logical pixel.
    let software_screen = SoftwareScreen::install(PhysicalSize::new(1080, 1920), 3.0).unwrap();
    let window = AppWindow::new().unwrap();
    window.show().unwrap();
    let background = window.global::<Palette>().get_background();
    let background = Rgb8Pixel::new(background.red(), background.green(), background.blue());
    let directory = std::env::var_os(RENDER_DIRECTORY_VARIABLE).map(PathBuf::from);

    for (language, language_name) in [
        (Language::English, "en"),
        (Language::BrazilianPortuguese, "pt-BR"),
    ] {
        language.select().unwrap();
        let mut frames = Vec::new();
        for (screen, screen_name) in [(Screen::Home, "home"), (Screen::About, "about")] {
            window.set_screen(screen);
            let frame = software_screen.draw();
            assert!(
                frame.percent_of_colour(background, 0..frame.height()) < 99,
                "the {screen_name} screen in {language_name} draws next to nothing"
            );
            if let Some(directory) = &directory {
                frame
                    .write_png(&directory.join(format!("{screen_name}-{language_name}.png")))
                    .unwrap();
            }
            frames.push(frame);
        }
        assert!(
            frames[0] != frames[1],
            "the home and About screens in {language_name} look the same"
        );
    }
}
