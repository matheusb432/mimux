//! Whether a page reloads after its server changed wire contracts.
//!
//! A page that stays open across a server update, such as an installed app resumed from the
//! background, keeps running the client it loaded and cannot decode the updated server's frames.
//! Reloading fetches the client that server now serves. A page calling another paired computer
//! keeps running: that computer serving another version is not something a reload fixes. Nor is a
//! server that runs an older build than the page: the service worker keeps the newer client the
//! page came from, so a reload would start it again.
//!
//! The service worker answers a reload's navigation from its cache when the server is slow to,
//! as it is on a cellular link that just woke, so the page reloads only once the worker holds
//! the new shell; a reload onto the old shell would keep the old client, since the page reloads
//! once per contract.

use mimux_models::connections::build_identity::BuildOrder;

use crate::shared::app_shell::AppShellCache;

/// Decides whether to reload after an authentication check reported `server_contract` from a
/// server whose build stands at `server_order` against the client's.
///
/// `reloaded_for` is the server contract a previous reload in this tab was for; reloading again
/// for it would loop when the reload still yields the old client.
#[must_use]
pub(super) fn reload_for_contract(
    calls_page_computer: bool,
    client_contract: &str,
    server_contract: &str,
    server_order: BuildOrder,
    reloaded_for: Option<&str>,
) -> bool {
    calls_page_computer
        && server_contract != client_contract
        && server_order != BuildOrder::Older
        && reloaded_for != Some(server_contract)
}

/// Whether a reload starts the server's new client once the service worker reported `cache`.
#[must_use]
pub(super) fn reload_reaches_new_client(cache: AppShellCache) -> bool {
    match cache {
        AppShellCache::Cached | AppShellCache::NoServiceWorker => true,
        AppShellCache::Failed => false,
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::build_identity::BuildOrder;

    use super::{reload_for_contract, reload_reaches_new_client};
    use crate::shared::app_shell::AppShellCache;

    #[test]
    fn a_page_reloads_once_when_its_own_server_changed_contracts() {
        for order in [BuildOrder::Newer, BuildOrder::Unordered] {
            assert!(reload_for_contract(true, "old", "new", order, None));
            assert!(reload_for_contract(
                true,
                "old",
                "newer",
                order,
                Some("new")
            ));
            assert!(!reload_for_contract(true, "old", "new", order, Some("new")));
        }
    }

    #[test]
    fn a_matching_contract_or_another_computer_keeps_the_page() {
        let order = BuildOrder::Newer;
        assert!(!reload_for_contract(true, "same", "same", order, None));
        assert!(!reload_for_contract(false, "old", "new", order, None));
    }

    #[test]
    fn an_older_server_keeps_the_newer_client_the_page_runs() {
        assert!(!reload_for_contract(
            true,
            "new",
            "old",
            BuildOrder::Older,
            None
        ));
    }

    #[test]
    fn a_page_waits_to_reload_until_the_new_shell_is_cached() {
        assert!(reload_reaches_new_client(AppShellCache::Cached));
        assert!(reload_reaches_new_client(AppShellCache::NoServiceWorker));
        assert!(!reload_reaches_new_client(AppShellCache::Failed));
    }
}
