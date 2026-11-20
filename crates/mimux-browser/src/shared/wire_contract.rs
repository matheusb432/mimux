//! Requests for the authentication gate to recheck the server's wire contract.

use std::{cell::Cell, rc::Rc};

use leptos::prelude::*;

thread_local! {
    /// The check the authentication gate provides, for reports from outside the component tree.
    static REGISTERED: Cell<Option<WireContractCheck>> = const { Cell::new(None) };
}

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

    /// Makes this the check that [`report_server_contract`] requests.
    pub(crate) fn register(self) {
        REGISTERED.set(Some(self));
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

/// Requests a recheck when a server reported a wire contract other than this client's.
pub(crate) fn report_server_contract(server_contract: &str) {
    if reports_other_contract(server_contract, mimux_wire::WIRE_CONTRACT)
        && let Some(check) = REGISTERED.get()
    {
        check.request();
    }
}

/// Servers that predate reporting their contract report an empty one.
fn reports_other_contract(server_contract: &str, client_contract: &str) -> bool {
    !server_contract.is_empty() && server_contract != client_contract
}

#[cfg(test)]
mod tests {
    use super::reports_other_contract;

    #[test]
    fn only_a_reported_contract_that_differs_requests_a_recheck() {
        assert!(reports_other_contract("new", "old"));
        assert!(!reports_other_contract("old", "old"));
        assert!(!reports_other_contract("", "old"));
    }
}
