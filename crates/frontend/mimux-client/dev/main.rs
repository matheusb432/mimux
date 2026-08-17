#[path = "../src/shared/theme/application_theme_context.rs"]
mod application_theme_context;
#[path = "../src/shared/theme/application_theme_palette.rs"]
mod application_theme_palette;
#[path = "../src/shared/ui/bottom_shelf.rs"]
mod bottom_shelf;
#[path = "../src/shared/ui/button.rs"]
mod button;
#[path = "../src/shared/ui/icon_button.rs"]
mod icon_button;
#[path = "../src/shared/ui/lucide_icon.rs"]
mod lucide_icon;
mod preview;
mod stories;
#[path = "../src/shared/ui/tab_rail.rs"]
mod tab_rail;

fn main() {
    holt_book::run_book();
}
