use mimux_models::ghostty::PreviewOwner;

use super::{Desktop, ports::DesktopSettings, require_desktop_shader};

#[cqrsy::command]
pub fn execute(
    owner: &PreviewOwner,
    desktop: &mut Desktop,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    desktop.require_preview_owner(owner)?;
    require_desktop_shader::execute(&desktop.appearance, settings)?;
    let mut saved = desktop.saved.clone();
    saved
        .appearance
        .shaders
        .clone_from(&desktop.appearance.shaders);
    settings.save(&saved)?;
    desktop.saved = saved;
    desktop.previewing = desktop.appearance != desktop.saved.appearance;
    if !desktop.previewing {
        desktop.preview_owner = None;
        desktop.preview_deadline = None;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::Ordering,
        time::{Duration, Instant},
    };

    use mimux_models::ghostty::{Appearance, FontSize, PreviewOwner, ShaderPath, ShaderStack};

    use crate::ghostty::{
        expire_desktop_preview,
        ports::DesktopSettings,
        preview_desktop_appearance::{self, PreviewDesktopAppearance},
        save_desktop_shaders,
        test_support::fixture,
    };

    #[tokio::test]
    async fn selected_shaders_persist_without_saving_other_appearance_changes() -> anyhow::Result<()>
    {
        for font_size in [None, Some(FontSize::try_new(18)?)] {
            let mut fixture = fixture().await?;
            *fixture.settings.shader_size.lock().unwrap() = Some(128);
            let owner = PreviewOwner::try_new(7)?;
            let now = Instant::now();
            let shaders = Some(ShaderStack::try_new(vec![ShaderPath::try_new(
                std::path::absolute("shader.glsl")?,
            )?])?);
            preview_desktop_appearance::execute(
                PreviewDesktopAppearance {
                    appearance: Appearance {
                        shaders: shaders.clone(),
                        font_size: font_size.clone(),
                        ..Appearance::default()
                    },
                    owner: PreviewOwner::try_new(7)?,
                    now,
                },
                &mut fixture.desktop,
                &fixture.renderer,
                &fixture.settings,
            )
            .await?;
            save_desktop_shaders::execute(&owner, &mut fixture.desktop, &fixture.settings)?;
            let saved = fixture.settings.load()?;
            assert_eq!(saved.appearance.shaders, shaders);
            assert_eq!(saved.appearance.font_size, None);
            assert_eq!(fixture.desktop.state().appearance.font_size, font_size);
            assert_eq!(fixture.desktop.state().previewing, font_size.is_some());
            assert_eq!(
                fixture.desktop.state().preview_owner,
                font_size.as_ref().map(|_| 7)
            );
            expire_desktop_preview::execute(
                now + Duration::from_secs(15),
                &mut fixture.desktop,
                &fixture.renderer,
                &fixture.settings,
            )
            .await?;
            assert_eq!(fixture.desktop.state().appearance, saved.appearance);
            assert_eq!(*fixture.settings.config.lock().unwrap(), saved.appearance);
        }
        Ok(())
    }

    #[tokio::test]
    async fn rejected_shader_saves_preserve_the_previous_selection() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        let owner = PreviewOwner::try_new(7)?;
        let now = Instant::now();
        preview_desktop_appearance::execute(
            PreviewDesktopAppearance {
                appearance: Appearance {
                    shaders: Some(ShaderStack::default()),
                    ..Appearance::default()
                },
                owner: PreviewOwner::try_new(7)?,
                now,
            },
            &mut fixture.desktop,
            &fixture.renderer,
            &fixture.settings,
        )
        .await?;
        assert!(
            save_desktop_shaders::execute(
                &PreviewOwner::try_new(8)?,
                &mut fixture.desktop,
                &fixture.settings
            )
            .is_err()
        );
        fixture.settings.reject_save.store(true, Ordering::Relaxed);
        assert!(
            save_desktop_shaders::execute(&owner, &mut fixture.desktop, &fixture.settings).is_err()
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
        assert_eq!(fixture.desktop.state().appearance, Appearance::default());
        Ok(())
    }
}
