use mimux_models::ghostty::PreviewOwner;

use super::{
    Desktop,
    ports::{DesktopRenderer, DesktopSettings},
    restore_desktop_appearance::{self, RestoreDesktopAppearance},
};

/// Ends `owner`'s preview and shows the saved appearance again; refused while another owner
/// previews.
#[cqrsy::command]
pub async fn execute(
    owner: PreviewOwner,
    desktop: &mut Desktop,
    renderer: &impl DesktopRenderer,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    desktop.require_preview_owner(owner)?;
    restore_desktop_appearance::execute(
        RestoreDesktopAppearance::Reload,
        desktop,
        renderer,
        settings,
    )
    .await
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use mimux_models::ghostty::{Appearance, FontSize, PreviewOwner, WindowAppearance};

    use crate::ghostty::{
        preview_desktop_appearance::{self, PreviewDesktopAppearance},
        revert_desktop_appearance,
        test_support::fixture,
    };

    #[tokio::test]
    async fn only_the_previews_owner_reverts_it() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        let owner = PreviewOwner::try_new(7)?;
        let appearance = Appearance::uniform(WindowAppearance {
            font_size: Some(FontSize::try_new(18)?),
            ..WindowAppearance::default()
        });
        preview_desktop_appearance::execute(
            PreviewDesktopAppearance {
                appearance: appearance.clone(),
                owner: PreviewOwner::try_new(7)?,
            },
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert_eq!(fixture.desktop.state().appearance, appearance);
        assert_eq!(fixture.desktop.state().preview_owner, Some(7));

        assert!(
            revert_desktop_appearance::execute(
                PreviewOwner::try_new(8)?,
                &mut fixture.desktop,
                &fixture.renderer,
                &fixture.settings,
            )
            .await
            .is_err()
        );
        let reloads = fixture.renderer.reloads.load(Ordering::Relaxed);
        revert_desktop_appearance::execute(
            owner,
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert_eq!(fixture.desktop.state().appearance, Appearance::default());
        assert!(!fixture.desktop.state().previewing);
        assert_eq!(
            *fixture.settings.config.lock().unwrap(),
            Appearance::default()
        );
        assert_eq!(
            fixture.renderer.reloads.load(Ordering::Relaxed),
            reloads + 1
        );
        Ok(())
    }
}
