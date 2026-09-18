#[path = "dialog/actions.rs"]
mod actions;
#[path = "dialog/backdrop.rs"]
mod backdrop;
#[path = "dialog/confirmation_dialog.rs"]
mod confirmation_dialog;
#[path = "dialog/modal.rs"]
mod modal;
#[path = "dialog/notifications.rs"]
mod notifications;
#[path = "dialog/root.rs"]
mod root;
#[path = "dialog/sheet.rs"]
mod sheet;
#[path = "dialog/surface.rs"]
mod surface;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DialogModalHeader {
    #[default]
    Dialog,
    Page,
}

pub use actions::DialogActions;
pub use backdrop::DialogBackdrop;
pub(super) use backdrop::DialogPresentation;
pub use confirmation_dialog::{
    ConfirmationDialog, ConfirmationDialogContent, ConfirmationDialogTrigger,
    ConfirmationDialogTriggerPresentation,
};
pub use modal::{DialogModal, DialogModalSize};
pub use notifications::DialogNotificationProvider;
pub use root::{
    DialogControl, DialogRoot, DialogRootPresentation, DialogTrigger, DialogTriggerPresentation,
    use_dialog_control,
};
pub use sheet::{DialogSheet, DialogSheetPresentation};
