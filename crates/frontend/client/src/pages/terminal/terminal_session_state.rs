use std::rc::Rc;

use leptos::prelude::*;
use send_wrapper::SendWrapper;

use super::terminal_model::{MouseTracking, TerminalGridCell, TerminalModifier};

pub(in crate::pages::terminal) type TerminalSendFunction = SendWrapper<Rc<dyn Fn(&[u8])>>;
pub(in crate::pages::terminal) type TerminalScrollFunction = SendWrapper<Rc<dyn Fn(i32)>>;
pub(in crate::pages::terminal) type TerminalFocusFunction = SendWrapper<Rc<dyn Fn()>>;
pub(in crate::pages::terminal) type TerminalDimensionsFunction =
    SendWrapper<Rc<dyn Fn() -> (u16, u16)>>;
pub(in crate::pages::terminal) type TerminalMouseTrackingFunction =
    SendWrapper<Rc<dyn Fn() -> MouseTracking>>;
pub(in crate::pages::terminal) type TerminalSelectFunction =
    SendWrapper<Rc<dyn Fn(TerminalGridCell, TerminalGridCell)>>;
pub(in crate::pages::terminal) type TerminalSelectionTextFunction =
    SendWrapper<Rc<dyn Fn() -> String>>;
pub(in crate::pages::terminal) type TerminalClearSelectionFunction = SendWrapper<Rc<dyn Fn()>>;

pub(in crate::pages::terminal) struct MountedTerminalCapabilities {
    pub send: TerminalSendFunction,
    pub focus: TerminalFocusFunction,
    pub scroll_wheel: TerminalScrollFunction,
    pub dimensions: TerminalDimensionsFunction,
    pub mouse_tracking: TerminalMouseTrackingFunction,
    pub select: TerminalSelectFunction,
    pub selection_text: TerminalSelectionTextFunction,
    pub clear_selection: TerminalClearSelectionFunction,
}

#[derive(Clone, Copy)]
pub(in crate::pages::terminal) struct TerminalSessionState {
    pub mounted_capabilities: RwSignal<Option<MountedTerminalCapabilities>>,
    pub armed_modifier: RwSignal<Option<TerminalModifier>>,
    pub attach_mode: RwSignal<Option<bool>>,
}

impl TerminalSessionState {
    pub(in crate::pages::terminal) fn new() -> Self {
        Self {
            mounted_capabilities: RwSignal::new(None),
            armed_modifier: RwSignal::new(None),
            attach_mode: RwSignal::new(None),
        }
    }
}
