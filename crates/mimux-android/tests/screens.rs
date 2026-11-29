use i_slint_backend_testing::ElementHandle;
use mimux_android::{AppWindow, Language, Screen};
use slint::{
    ComponentHandle as _,
    platform::{Key, WindowEvent, WindowEventDispatchResult},
};

fn open_app_window(language: Language) -> anyhow::Result<AppWindow> {
    i_slint_backend_testing::init_no_event_loop();
    let window = AppWindow::new()?;
    language.select()?;
    window.show()?;
    Ok(window)
}

fn press(window: &AppWindow, label: &str) -> anyhow::Result<()> {
    let element = ElementHandle::find_by_accessible_label(window, label).next();
    let Some(element) = element else {
        anyhow::bail!("nothing on screen is labelled {label:?}");
    };
    element.invoke_accessible_default_action();
    Ok(())
}

fn press_back_key(window: &AppWindow) -> anyhow::Result<WindowEventDispatchResult> {
    let text = slint::SharedString::from(Key::Back);
    let pressed = window
        .window()
        .dispatch_event_with_result(WindowEvent::KeyPressed { text: text.clone() })?;
    window
        .window()
        .dispatch_event_with_result(WindowEvent::KeyReleased { text })?;
    Ok(pressed)
}

fn text_of(window: &AppWindow, element_id: &str) -> Option<String> {
    ElementHandle::find_by_element_id(window, element_id)
        .next()
        .and_then(|element| element.accessible_label())
        .map(String::from)
}

#[test]
fn about_opens_from_home_and_either_back_returns_there() {
    let window = open_app_window(Language::English).unwrap();
    assert_eq!(window.get_screen(), Screen::Home);

    press(&window, "About").unwrap();
    assert_eq!(window.get_screen(), Screen::About);
    press(&window, "Back").unwrap();
    assert_eq!(window.get_screen(), Screen::Home);

    press(&window, "About").unwrap();
    assert_eq!(
        press_back_key(&window).unwrap(),
        WindowEventDispatchResult::Accepted
    );
    assert_eq!(window.get_screen(), Screen::Home);
}

#[test]
fn the_back_key_on_home_is_left_to_android_to_close_the_app() {
    let window = open_app_window(Language::English).unwrap();

    assert_ne!(
        press_back_key(&window).unwrap(),
        WindowEventDispatchResult::Accepted
    );
    assert_eq!(window.get_screen(), Screen::Home);
}

#[test]
fn the_screens_speak_english_by_default() {
    let window = open_app_window(Language::English).unwrap();
    assert_eq!(
        text_of(&window, "HomeScreen::empty-state").as_deref(),
        Some("Nothing here yet.")
    );
    press(&window, "About").unwrap();
    assert_eq!(
        text_of(&window, "AboutScreen::description").as_deref(),
        Some("A companion to Mimux on your computers.")
    );
}

#[test]
fn the_screens_speak_brazilian_portuguese_on_a_portuguese_device() {
    let window = open_app_window(Language::BrazilianPortuguese).unwrap();
    assert_eq!(
        text_of(&window, "HomeScreen::empty-state").as_deref(),
        Some("Nada por aqui ainda.")
    );
    press(&window, "Sobre").unwrap();
    assert_eq!(
        text_of(&window, "AboutScreen::description").as_deref(),
        Some("Um companheiro do Mimux nos seus computadores.")
    );
    press(&window, "Voltar").unwrap();
    assert_eq!(window.get_screen(), Screen::Home);
}
