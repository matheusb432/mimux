//! Keeps the terminal area drawing a frame on every tick of its GTK frame clock while an
//! animated custom shader runs, as Ghostty 1.3.1's renderer thread runs its draw timer
//! (`syncDrawTimer` in `src/renderer/Thread.zig`). Without one the area draws only when
//! something changes.

use std::cell::RefCell;

use gtk4::{glib, prelude::*};
use mimux_models::ghostty::config::CustomShaderAnimation;

pub(crate) struct ShaderAnimation {
    area: glib::WeakRef<gtk4::GLArea>,
    tick: RefCell<Option<gtk4::TickCallbackId>>,
}

impl ShaderAnimation {
    pub(crate) fn new(area: &gtk4::GLArea) -> Self {
        Self {
            area: area.downgrade(),
            tick: RefCell::new(None),
        }
    }

    /// Starts drawing on every frame clock tick, or stops. GTK ticks only while the area is
    /// mapped, so a hidden window draws nothing.
    pub(crate) fn set_animating(&self, animating: bool) {
        if animating == self.tick.borrow().is_some() {
            return;
        }
        if !animating {
            if let Some(tick) = self.tick.take() {
                tick.remove();
            }
            return;
        }
        let Some(area) = self.area.upgrade() else {
            return;
        };
        let tick = area.add_tick_callback(|area, _| {
            area.queue_render();
            glib::ControlFlow::Continue
        });
        self.tick.replace(Some(tick));
    }
}

impl Drop for ShaderAnimation {
    fn drop(&mut self) {
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
    }
}

/// Whether `custom-shader-animation` lets an animated shader run on a surface whose focus is
/// `focused`.
pub(crate) fn animation_allowed(mode: CustomShaderAnimation, focused: bool) -> bool {
    match mode {
        CustomShaderAnimation::Disabled => false,
        CustomShaderAnimation::Focused => focused,
        CustomShaderAnimation::Always => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_animation_setting_follows_ghostty() {
        for focused in [false, true] {
            assert!(!animation_allowed(CustomShaderAnimation::Disabled, focused));
            assert!(animation_allowed(CustomShaderAnimation::Always, focused));
            assert_eq!(
                animation_allowed(CustomShaderAnimation::Focused, focused),
                focused
            );
        }
    }
}
