use std::time::{Duration, Instant};

use mimux_models::ghostty::{Appearance, PreviewOwner};

use super::{
    Desktop,
    ports::{DesktopRenderer, DesktopSettings},
    require_desktop_shader,
};

pub struct PreviewDesktopAppearance {
    pub appearance: Appearance,
    pub owner: PreviewOwner,
    pub now: Instant,
}

#[cqrsy::command]
pub async fn execute(
    command: PreviewDesktopAppearance,
    desktop: &mut Desktop,
    renderer: &impl DesktopRenderer,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    desktop.require_preview_owner(&command.owner)?;
    require_desktop_shader::execute(&command.appearance, settings)?;
    settings.write_config(&command.appearance)?;
    renderer.reload().await?;
    desktop.state.appearance = command.appearance;
    desktop.state.previewing = desktop.state.appearance != desktop.saved.appearance;
    desktop.state.preview_owner = desktop.state.previewing.then(|| command.owner.into_inner());
    desktop.preview_deadline = desktop
        .state
        .previewing
        .then(|| command.now + Duration::from_secs(15));
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::Ordering,
        time::{Duration, Instant},
    };

    use mimux_models::ghostty::{Appearance, FontSize, PreviewOwner, ShaderPath, ShaderStack};

    use super::PreviewDesktopAppearance;
    use crate::ghostty::{
        change_desktop_profile, expire_desktop_preview,
        ports::DesktopSettings,
        preview_desktop_appearance, save_desktop_appearance,
        test_support::{fixture, id},
    };

    fn preview(now: Instant, owner: u32) -> PreviewDesktopAppearance {
        PreviewDesktopAppearance {
            appearance: Appearance {
                font_size: Some(FontSize::try_new(18).unwrap()),
                ..Appearance::default()
            },
            owner: PreviewOwner::try_new(owner).unwrap(),
            now,
        }
    }

    #[tokio::test]
    async fn preview_has_one_owner_and_renewal_extends_its_expiry() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        let now = Instant::now();
        preview_desktop_appearance::execute(
            preview(now, 7),
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert!(
            preview_desktop_appearance::execute(
                preview(now, 8),
                &mut fixture.desktop,
                &fixture.renderer,
                &fixture.settings
            )
            .await
            .is_err()
        );
        preview_desktop_appearance::execute(
            preview(now + Duration::from_secs(5), 7),
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        expire_desktop_preview::execute(
            now + Duration::from_secs(15),
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert!(fixture.desktop.state().previewing);
        assert_eq!(fixture.desktop.state().preview_owner, Some(7));
        expire_desktop_preview::execute(
            now + Duration::from_secs(20),
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert!(!fixture.desktop.state().previewing);
        assert_eq!(fixture.desktop.state().preview_owner, None);
        assert_eq!(
            *fixture.settings.config.lock().unwrap(),
            Appearance::default()
        );
        Ok(())
    }

    #[tokio::test]
    async fn selecting_profile_keeps_preview_unsaved_until_explicit_save() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        preview_desktop_appearance::execute(
            preview(Instant::now(), 7),
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        change_desktop_profile::execute(
            id(2),
            &mut fixture.desktop,
            &fixture.client,
            &fixture.settings,
        )
        .await?;
        let saved = fixture.settings.load()?;
        assert_eq!(saved.profile, Some(2));
        assert_eq!(saved.appearance, Appearance::default());
        assert_eq!(
            fixture.desktop.state().appearance.font_size,
            Some(FontSize::try_new(18)?)
        );
        assert!(fixture.desktop.state().previewing);
        save_desktop_appearance::execute(
            &PreviewOwner::try_new(7)?,
            &mut fixture.desktop,
            &fixture.settings,
        )?;
        assert_eq!(
            fixture.settings.load()?.appearance.font_size,
            Some(FontSize::try_new(18)?)
        );
        assert!(!fixture.desktop.state().previewing);
        Ok(())
    }

    #[tokio::test]
    async fn failed_save_keeps_preview_owned_and_restores_saved_appearance_on_expiry()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        let now = Instant::now();
        preview_desktop_appearance::execute(
            preview(now, 7),
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        fixture.settings.reject_save.store(true, Ordering::Relaxed);
        assert!(
            save_desktop_appearance::execute(
                &PreviewOwner::try_new(7)?,
                &mut fixture.desktop,
                &fixture.settings
            )
            .is_err()
        );
        assert_eq!(fixture.settings.load()?.appearance, Appearance::default());
        assert_eq!(fixture.desktop.state().preview_owner, Some(7));
        expire_desktop_preview::execute(
            now + Duration::from_secs(15),
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert_eq!(
            *fixture.settings.config.lock().unwrap(),
            Appearance::default()
        );
        assert_eq!(fixture.desktop.state().appearance, Appearance::default());
        Ok(())
    }

    #[tokio::test]
    async fn unavailable_or_oversized_shader_is_rejected_before_config_or_renderer_changes()
    -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        for size in [None, Some(4 * 1024 * 1024 + 1)] {
            *fixture.settings.shader_size.lock().unwrap() = size;
            assert!(
                preview_desktop_appearance::execute(
                    PreviewDesktopAppearance {
                        appearance: Appearance {
                            shaders: Some(ShaderStack::try_new(vec![ShaderPath::try_new(
                                std::path::absolute("shader.glsl")?,
                            )?])?),
                            ..Appearance::default()
                        },
                        owner: PreviewOwner::try_new(7)?,
                        now: Instant::now()
                    },
                    &mut fixture.desktop,
                    &fixture.renderer,
                    &fixture.settings
                )
                .await
                .is_err()
            );
        }
        assert_eq!(
            *fixture.settings.config.lock().unwrap(),
            Appearance::default()
        );
        assert_eq!(fixture.renderer.reloads.load(Ordering::Relaxed), 0);
        Ok(())
    }

    #[tokio::test]
    async fn saving_rechecks_shader_file_after_preview() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        *fixture.settings.shader_size.lock().unwrap() = Some(4 * 1024 * 1024);
        preview_desktop_appearance::execute(
            PreviewDesktopAppearance {
                appearance: Appearance {
                    shaders: Some(ShaderStack::try_new(vec![ShaderPath::try_new(
                        std::path::absolute("shader.glsl")?,
                    )?])?),
                    ..Appearance::default()
                },
                owner: PreviewOwner::try_new(7)?,
                now: Instant::now(),
            },
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        for size in [None, Some(4 * 1024 * 1024 + 1)] {
            *fixture.settings.shader_size.lock().unwrap() = size;
            assert!(
                save_desktop_appearance::execute(
                    &PreviewOwner::try_new(7)?,
                    &mut fixture.desktop,
                    &fixture.settings,
                )
                .is_err()
            );
            assert_eq!(fixture.settings.load()?.appearance, Appearance::default());
            assert_eq!(fixture.desktop.state().preview_owner, Some(7));
        }
        Ok(())
    }
}
