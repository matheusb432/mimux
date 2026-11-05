use mimux_models::ghostty::{Appearance, PreviewOwner};

use super::{
    Desktop,
    ports::{DesktopRenderer, DesktopSettings},
    require_desktop_shader,
};

/// Shows `appearance` without saving it. The preview lasts until its owner saves or reverts it,
/// or the native controller ends it once the owner's process is gone.
pub struct PreviewDesktopAppearance {
    pub appearance: Appearance,
    pub owner: PreviewOwner,
}

#[cqrsy::command]
pub async fn execute(
    command: PreviewDesktopAppearance,
    desktop: &mut Desktop,
    renderer: &impl DesktopRenderer,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    desktop.require_preview_owner(command.owner)?;
    require_desktop_shader::execute(&command.appearance, settings)?;
    settings.write_config(&command.appearance)?;
    renderer.reload().await?;
    desktop.appearance = command.appearance;
    desktop.previewing = desktop.appearance != desktop.saved.appearance;
    desktop.preview_owner = desktop.previewing.then_some(command.owner);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use mimux_models::ghostty::{Appearance, FontSize, PreviewOwner, ShaderPath, ShaderStack};

    use super::PreviewDesktopAppearance;
    use crate::ghostty::{
        change_desktop_profile,
        ports::DesktopSettings,
        preview_desktop_appearance, revert_desktop_appearance, save_desktop_appearance,
        test_support::{fixture, id},
    };

    fn preview(owner: u32) -> PreviewDesktopAppearance {
        PreviewDesktopAppearance {
            appearance: Appearance {
                font_size: Some(FontSize::try_new(18).unwrap()),
                ..Appearance::default()
            },
            owner: PreviewOwner::try_new(owner).unwrap(),
        }
    }

    #[tokio::test]
    async fn preview_has_one_owner_who_can_preview_again() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        preview_desktop_appearance::execute(
            preview(7),
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert!(
            preview_desktop_appearance::execute(
                preview(8),
                &mut fixture.desktop,
                &fixture.renderer,
                &fixture.settings
            )
            .await
            .is_err()
        );
        preview_desktop_appearance::execute(
            preview(7),
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert!(fixture.desktop.state().previewing);
        assert_eq!(fixture.desktop.state().preview_owner, Some(7));
        Ok(())
    }

    #[tokio::test]
    async fn selecting_profile_keeps_preview_unsaved_until_explicit_save() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        preview_desktop_appearance::execute(
            preview(7),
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
            PreviewOwner::try_new(7)?,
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
    async fn failed_save_keeps_preview_owned_until_its_owner_reverts_it() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        preview_desktop_appearance::execute(
            preview(7),
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        fixture.settings.reject_save.store(true, Ordering::Relaxed);
        assert!(
            save_desktop_appearance::execute(
                PreviewOwner::try_new(7)?,
                &mut fixture.desktop,
                &fixture.settings
            )
            .is_err()
        );
        assert_eq!(fixture.settings.load()?.appearance, Appearance::default());
        assert_eq!(fixture.desktop.state().preview_owner, Some(7));
        revert_desktop_appearance::execute(
            PreviewOwner::try_new(7)?,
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
                    PreviewOwner::try_new(7)?,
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
