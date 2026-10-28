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
    use std::{
        sync::atomic::Ordering,
        time::{Duration, Instant},
    };

    use mimux_models::ghostty::{Appearance, FontSize, PreviewOwner};

    use crate::ghostty::{
        expire_desktop_preview,
        preview_desktop_appearance::{self, PreviewDesktopAppearance, PreviewLease},
        revert_desktop_appearance,
        test_support::fixture,
    };

    #[tokio::test]
    async fn a_held_preview_outlasts_expiry_until_its_owner_reverts_it() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        let owner = PreviewOwner::try_new(7)?;
        let appearance = Appearance {
            font_size: Some(FontSize::try_new(18)?),
            ..Appearance::default()
        };
        preview_desktop_appearance::execute(
            PreviewDesktopAppearance {
                appearance: appearance.clone(),
                owner: PreviewOwner::try_new(7)?,
                lease: PreviewLease::Held,
            },
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        expire_desktop_preview::execute(
            Instant::now() + Duration::from_secs(3600),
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
