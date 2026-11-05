//! Whether a page reloads after its server changed wire contracts.
//!
//! A page that stays open across a server update, such as an installed app resumed from the
//! background, keeps running the client it loaded and cannot decode the updated server's frames.
//! Reloading fetches the client that server now serves. A page calling another paired computer
//! keeps running: that computer serving another version is not something a reload fixes.

/// Decides whether to reload after an authentication check reported `server_contract`.
///
/// `reloaded_for` is the server contract a previous reload in this tab was for; reloading again
/// for it would loop when the reload still yields the old client.
#[must_use]
pub(super) fn reload_for_contract(
    calls_page_computer: bool,
    client_contract: &str,
    server_contract: &str,
    reloaded_for: Option<&str>,
) -> bool {
    calls_page_computer
        && server_contract != client_contract
        && reloaded_for != Some(server_contract)
}

#[cfg(test)]
mod tests {
    use super::reload_for_contract;

    #[test]
    fn a_page_reloads_once_when_its_own_server_changed_contracts() {
        assert!(reload_for_contract(true, "old", "new", None));
        assert!(reload_for_contract(true, "old", "newer", Some("new")));
        assert!(!reload_for_contract(true, "old", "new", Some("new")));
    }

    #[test]
    fn a_matching_contract_or_another_computer_keeps_the_page() {
        assert!(!reload_for_contract(true, "same", "same", None));
        assert!(!reload_for_contract(false, "old", "new", None));
    }
}
