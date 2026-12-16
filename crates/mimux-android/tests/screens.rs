use std::{cell::RefCell, rc::Rc};

use i_slint_backend_testing::ElementHandle;
use mimux_android::{
    AppWindow, ComputerState, Language, Screen, Theme, ThemeName, ThemeSetting, UpdateStatus,
};
use slint::{
    ComponentHandle as _, LogicalPosition, LogicalSize,
    language::ColorScheme,
    platform::{Key, WindowEvent, WindowEventDispatchResult},
};

use crate::support::samples::{
    MANY_COMPUTERS_MORE, RELAY_NOT_RUNNING, RELAY_RUNNING, Sample, offered_update,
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

/// The names the window asks to wake, in order.
fn wake_requests(window: &AppWindow) -> Rc<RefCell<Vec<String>>> {
    let requests = Rc::new(RefCell::new(Vec::new()));
    let recorded = requests.clone();
    window.on_wake_requested(move |name| recorded.borrow_mut().push(name.into()));
    requests
}

#[test]
fn settings_open_from_home_and_about_from_settings_and_either_back_goes_up_a_level() {
    let window = open_app_window(Language::English).unwrap();
    assert_eq!(window.get_screen(), Screen::Home);

    press(&window, "Settings").unwrap();
    assert_eq!(window.get_screen(), Screen::Settings);
    press(&window, "About").unwrap();
    assert_eq!(window.get_screen(), Screen::About);
    press(&window, "Back").unwrap();
    assert_eq!(window.get_screen(), Screen::Settings);
    press(&window, "Back").unwrap();
    assert_eq!(window.get_screen(), Screen::Home);

    press(&window, "Settings").unwrap();
    press(&window, "About").unwrap();
    for expected in [Screen::Settings, Screen::Home] {
        assert_eq!(
            press_back_key(&window).unwrap(),
            WindowEventDispatchResult::Accepted
        );
        assert_eq!(window.get_screen(), expected);
    }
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
        text_of(&window, "NoComputers::empty-title").as_deref(),
        Some("No computers on this phone yet")
    );
    press(&window, "Settings").unwrap();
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
        text_of(&window, "NoComputers::empty-title").as_deref(),
        Some("Nenhum computador neste celular ainda")
    );
    press(&window, "Configurações").unwrap();
    press(&window, "Sobre").unwrap();
    assert_eq!(
        text_of(&window, "AboutScreen::description").as_deref(),
        Some("Um companheiro do Mimux nos seus computadores.")
    );
    press(&window, "Voltar").unwrap();
    assert_eq!(window.get_screen(), Screen::Settings);
}

#[test]
fn a_computer_asleep_wakes_from_its_button_only_on_the_home_network() {
    let window = open_app_window(Language::BrazilianPortuguese).unwrap();
    let requests = wake_requests(&window);

    Sample::OneAsleep.state().unwrap().show(&window);
    press(&window, "Acordar tower").unwrap();
    assert_eq!(*requests.borrow(), ["tower"]);

    Sample::OffHomeNetwork.state().unwrap().show(&window);
    press(&window, "Acordar tower").unwrap();
    assert_eq!(
        *requests.borrow(),
        ["tower"],
        "a wake off the home network went out"
    );
}

#[test]
fn a_computer_being_checked_does_not_offer_a_premature_wake() {
    let window = open_app_window(Language::English).unwrap();
    let mut home = Sample::AllAwake.state().unwrap();
    home.computers[0].state = ComputerState::Checking;
    home.show(&window);

    let count = |label: &str| ElementHandle::find_by_accessible_label(&window, label).count();
    assert_eq!(count("Checking…"), 1);
    assert_eq!(count("Awake"), 1);
    Language::BrazilianPortuguese.select().unwrap();
    assert_eq!(count("Verificando…"), 1);
    assert_eq!(count("Acordar tower"), 0);

    Sample::AllAwake.state().unwrap().show(&window);
    assert_eq!(count("Verificando…"), 0);
    assert_eq!(count("Acordar tower"), 0);
}

#[test]
fn a_computer_whose_state_is_unknown_can_be_woken_but_not_where_the_network_is_unknown() {
    let window = open_app_window(Language::English).unwrap();
    let requests = wake_requests(&window);

    Sample::ComputerUnknown.state().unwrap().show(&window);
    press(&window, "Wake tower").unwrap();
    assert_eq!(*requests.borrow(), ["tower"]);

    Sample::NetworkUnknown.state().unwrap().show(&window);
    press(&window, "Wake tower").unwrap();
    assert_eq!(*requests.borrow(), ["tower"]);
}

#[test]
fn the_home_screen_scrolls_to_computers_below_its_bottom() {
    let window = open_app_window(Language::English).unwrap();
    window.window().set_size(LogicalSize::new(360.0, 640.0));
    Sample::ManyComputers.state().unwrap().show(&window);
    let last = format!("Wake lab-{MANY_COMPUTERS_MORE}");
    let position_of_last = || {
        ElementHandle::find_by_accessible_label(&window, &last)
            .next()
            .map(|wake| (wake.absolute_position().y, wake.size().height))
    };
    // Slint creates the cards below the screen as they scroll into view.
    if let Some((top, _)) = position_of_last() {
        assert!(
            top > 640.0,
            "the last computer starts below the screen, at {top}"
        );
    }

    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(180.0, 400.0),
            delta_x: 0.0,
            delta_y: -2000.0,
        });

    let (top, height) = position_of_last().unwrap();
    assert!(
        top + height <= 640.0,
        "the last computer's Wake scrolled into view, to {top}"
    );
}

#[test]
fn a_wake_that_failed_is_tried_again_from_its_card() {
    let window = open_app_window(Language::English).unwrap();
    let requests = wake_requests(&window);

    Sample::WakeFailed.state().unwrap().show(&window);
    press(&window, "Try again").unwrap();
    assert_eq!(*requests.borrow(), ["tower"]);
}

#[test]
fn a_theme_chosen_in_settings_shows_at_once_and_is_handed_on_to_keep() {
    let window = open_app_window(Language::English).unwrap();
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let recorded = chosen.clone();
    window.on_theme_chosen(move |setting| recorded.borrow_mut().push(setting));
    let theme = window.global::<Theme>();

    press(&window, "Settings").unwrap();
    press(&window, "Fjord").unwrap();
    assert_eq!(theme.get_name(), ThemeName::Fjord);
    press(&window, "Follow the phone").unwrap();
    assert_eq!(theme.get_setting(), ThemeSetting::FollowPhone);
    assert_eq!(
        *chosen.borrow(),
        [ThemeSetting::Fjord, ThemeSetting::FollowPhone]
    );
}

#[test]
fn following_the_phone_shows_mimux_when_it_is_dark_and_paper_otherwise() {
    let window = open_app_window(Language::English).unwrap();
    let theme = window.global::<Theme>();
    assert_eq!(theme.get_setting(), ThemeSetting::FollowPhone);

    for (scheme, expected) in [
        (ColorScheme::Dark, ThemeName::Mimux),
        (ColorScheme::Light, ThemeName::Paper),
        // Android 8.1 has no dark setting.
        (ColorScheme::Unknown, ThemeName::Paper),
    ] {
        theme.set_phone_color_scheme(scheme);
        assert_eq!(theme.get_name(), expected, "{scheme:?}");
    }
}

#[test]
fn the_home_screen_says_whether_the_relay_runs_and_at_which_address() {
    let relay_line = |window: &AppWindow| text_of(window, "HomeScreen::relay-line");
    let window = open_app_window(Language::English).unwrap();
    RELAY_RUNNING.show(&window);
    assert_eq!(
        relay_line(&window).as_deref(),
        Some(
            "Wake relay is running Other devices on the tailnet can wake a computer at http://100.64.0.12:7979/"
        )
    );
    let [_, (no_tailnet, _), ..] = RELAY_NOT_RUNNING;
    no_tailnet.show(&window);
    assert_eq!(
        relay_line(&window).as_deref(),
        Some(
            "Wake relay is stopped Tailscale is off on this phone. The relay starts once it connects."
        )
    );

    Language::BrazilianPortuguese.select().unwrap();
    RELAY_RUNNING.show(&window);
    assert_eq!(
        relay_line(&window).as_deref(),
        Some(
            "Acordar à distância está ativo Outros aparelhos na tailnet podem acordar um computador em http://100.64.0.12:7979/"
        )
    );
}

fn shows(window: &AppWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .is_some()
}

/// Shows an offered update in `language`, whose notice is titled `title` and whose button is
/// `button`, and presses that button.
fn an_offered_update_installs_from_its_button(
    language: Language,
    title: &str,
    button: &str,
) -> anyhow::Result<()> {
    let window = open_app_window(language)?;
    let requests = Rc::new(RefCell::new(0));
    let recorded = requests.clone();
    window.on_update_requested(move || *recorded.borrow_mut() += 1);
    assert!(!shows(&window, title));

    offered_update(UpdateStatus::Available)?.show(&window);
    assert!(shows(&window, title));
    press(&window, button)?;
    assert_eq!(*requests.borrow(), 1);

    offered_update(UpdateStatus::Downloading)?.show(&window);
    assert!(
        press(&window, button).is_err(),
        "no button while it downloads"
    );
    UpdateStatus::Current.show(&window);
    assert!(!shows(&window, title));
    Ok(())
}

#[test]
fn an_offered_update_installs_from_its_button_in_english() {
    an_offered_update_installs_from_its_button(Language::English, "Update available", "Update")
        .unwrap();
}

#[test]
fn an_offered_update_installs_from_its_button_in_brazilian_portuguese() {
    an_offered_update_installs_from_its_button(
        Language::BrazilianPortuguese,
        "Atualização disponível",
        "Atualizar",
    )
    .unwrap();
}

#[test]
fn every_update_state_speaks_brazilian_portuguese() {
    let window = open_app_window(Language::BrazilianPortuguese).unwrap();
    for (status, title) in [
        (
            offered_update(UpdateStatus::Downloading).unwrap(),
            "Baixando a atualização",
        ),
        (
            offered_update(UpdateStatus::Confirming).unwrap(),
            "Confirme a atualização",
        ),
        (
            offered_update(UpdateStatus::NeedsPermission).unwrap(),
            "Permita que o Mimux instale a atualização",
        ),
        (
            offered_update(UpdateStatus::Failed).unwrap(),
            "A atualização não foi instalada",
        ),
    ] {
        status.show(&window);
        assert!(shows(&window, title), "{status:?}");
    }
}

#[test]
fn manual_setup_persists_edits_and_requires_confirmation_to_remove() {
    let window = open_app_window(Language::English).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let file = mimux_android::ComputerListFile::in_directory(directory.path());
    mimux_android::ComputerListFile::connect_editor(&window, Some(file.clone()), || {});
    press(&window, "Add computer").unwrap();
    press(&window, "Save").unwrap();
    assert!(shows(&window, "Enter a computer name."));
    assert!(file.load().unwrap().is_none());

    let mut form = window.get_form();
    form.name = "desk".into();
    form.mac = "02:00:00:00:00:0a".into();
    form.gateway = "02:00:00:00:00:01".into();
    form.addresses = "desk.local, 192.0.2.10".into();
    form.origins = "https://desk.example.test".into();
    window.set_form(form);
    press(&window, "Laptop").unwrap();
    press(&window, "Save").unwrap();
    assert_eq!(window.get_screen(), Screen::Home);
    let saved = file.load().unwrap().unwrap();
    assert!(
        std::fs::read_to_string(file.path())
            .unwrap()
            .starts_with("# Managed by Mimux for Android.\n")
    );
    assert_eq!(saved.computers()[0].addresses.as_slice().len(), 2);
    assert_eq!(saved.page_origins().unwrap().len(), 1);

    window.invoke_edit_requested("desk".into());
    let mut edited = window.get_form();
    assert!(edited.laptop);
    edited.name = "studio".into();
    window.set_form(edited);
    press(&window, "Save").unwrap();
    let renamed = file.load().unwrap().unwrap();
    assert_eq!(renamed.computers().len(), 1);
    assert_eq!(renamed.computers()[0].name.as_str(), "studio");

    window.invoke_edit_requested("studio".into());
    press(&window, "Remove").unwrap();
    assert_eq!(file.load().unwrap().unwrap(), renamed);
    press(&window, "Confirm removal").unwrap();
    assert_eq!(file.load().unwrap().unwrap().computers(), []);
}

#[test]
fn scanning_a_list_requires_review_before_trusting_its_servers() {
    let window = open_app_window(Language::English).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let file = mimux_android::ComputerListFile::in_directory(directory.path());
    mimux_android::ComputerListFile::connect_editor(&window, Some(file.clone()), || {});
    press(&window, "Add computer").unwrap();
    window.invoke_scanned("unrelated".into());
    assert!(shows(&window, "This QR code has no valid Mimux computers."));
    window.invoke_scanned(
        r#"
page_origins = ["https://lab.example.test"]
[[computers]]
name = "lab"
mac = "02:00:00:00:00:0a"
home_gateway_mac = "02:00:00:00:00:01"
addresses = ["192.0.2.10"]
"#
        .into(),
    );
    assert!(shows(&window, "lab"));
    assert!(shows(&window, "https://lab.example.test"));
    assert!(file.load().unwrap().is_none());
    press(&window, "Import").unwrap();
    let saved = file.load().unwrap().unwrap();
    assert_eq!(saved.computers()[0].name.as_str(), "lab");
    assert_eq!(
        saved.page_origins().unwrap()[0].as_str(),
        "https://lab.example.test"
    );
}
