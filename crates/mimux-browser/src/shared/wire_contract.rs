//! Requests for the authentication gate to recheck the server's wire contract.

use std::rc::Rc;

use leptos::prelude::*;

/// Lets a stream that received a frame this client cannot decode ask whether the page's server was
/// updated, so a stale page reloads instead of retrying forever.
#[derive(Clone, Copy)]
pub(crate) struct WireContractCheck(Callback<()>);

impl WireContractCheck {
    pub(crate) fn new(request: Callback<()>) -> Self {
        Self(request)
    }

    pub(crate) fn request(self) {
        self.0.run(());
    }
}

/// Requests a recheck from the current context, if the authentication gate provides one.
pub(crate) fn use_wire_contract_check() -> Rc<dyn Fn()> {
    let check = use_context::<WireContractCheck>();
    Rc::new(move || {
        if let Some(check) = check {
            check.request();
        }
    })
}
