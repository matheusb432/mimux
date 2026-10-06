use mimux_models::ghostty::Appearance;

use super::ports::DesktopSettings;

/// Drops appearance choices made over a replaced Ghostty configuration, keeping the profile.
#[cqrsy::command]
pub fn execute(_: (), settings: &impl DesktopSettings) -> anyhow::Result<()> {
    let mut saved = settings.load()?;
    saved.appearance = Appearance::default();
    settings.save(&saved)
}

#[cfg(test)]
mod tests {
    use mimux_models::ghostty::{Appearance, FontSize};
    use mimux_wire::ghostty::SavedSettings;

    use crate::ghostty::{
        clear_desktop_appearance, ports::DesktopSettings, test_support::Settings,
    };

    #[test]
    fn clearing_keeps_the_remembered_profile() -> anyhow::Result<()> {
        let settings = Settings::new();
        settings.save(&SavedSettings {
            profile: Some(4),
            appearance: Appearance {
                font_size: Some(FontSize::try_new(16)?),
                ..Appearance::default()
            },
        })?;
        clear_desktop_appearance::execute((), &settings)?;
        let saved = settings.load()?;
        assert_eq!(saved.profile, Some(4));
        assert_eq!(saved.appearance, Appearance::default());
        Ok(())
    }
}
