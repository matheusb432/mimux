//! Remote hosts in the palette: their offers, offline and dormant hosts, the Hosts page, and
//! host diagnostics.

use super::*;

#[test]
fn a_stopped_tab_reattaches_while_dormant_host_offers_stay_hidden() {
    let mut fixture = Fixture::new();
    fixture.tabs = vec![(tab(7), local("alpha"), true)];
    fixture
        .palette
        .chosen_offer_hosts
        .insert(project_id("ALP"), host("rig"));
    assert_eq!(fixture.rows()[0], "Sessions: alpha -> Reattach");
    assert!(fixture.view().rows.iter().all(
        |row| !matches!(&row.host, Some(HostChip::Remote { host, .. }) if host.text == "rig")
    ));
    fixture.select("alpha");
    let request = fixture.request(PaletteCommand::Activate);
    assert_eq!(request.kind, PaletteRequestKind::Open(local("alpha")));
}

#[test]
fn searching_a_dormant_host_exposes_status_retry_and_explicit_diagnostics() {
    let mut fixture = Fixture::new();
    fixture.search("rig");
    let row = fixture.view().selected_row().unwrap().clone();
    assert_eq!(row.key, RowKey::Host(host("rig")));
    assert_eq!(row.verb, "Retry");
    assert_eq!(row.detail.text, "Not answering · Never reached");
    assert!(!row.detail.text.contains("connection refused"));
    fixture.command(PaletteCommand::ToggleHostDiagnostics);
    assert!(
        fixture
            .view()
            .selected_row()
            .unwrap()
            .detail
            .text
            .ends_with("connection refused")
    );
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::Refresh)
    );
}

#[test]
fn dormant_host_inspection_requires_its_name_or_the_hosts_view() {
    let mut fixture = Fixture::new();
    fixture.search("ri");
    assert!(
        fixture
            .view()
            .rows
            .iter()
            .all(|row| row.section != PaletteSection::Hosts)
    );
    fixture.open(PalettePage::Hosts, SessionsScope::Every);
    fixture.search("ri");
    assert_eq!(fixture.view().rows.len(), 1);
    assert_eq!(fixture.view().rows[0].key, RowKey::Host(host("rig")));
}

#[test]
fn offline_sessions_stay_in_open_tabs_and_out_of_generic_results() {
    let mut fixture = Fixture::new();
    let mut entry = fixture.catalog.sessions[0].clone();
    entry.session = remote("rig", "alpha");
    entry.live = true;
    fixture.catalog.sessions.push(entry);
    fixture.search("alpha");
    assert!(
        fixture
            .view()
            .rows
            .iter()
            .all(|row| row.key != RowKey::Session(remote("rig", "alpha")))
    );
    fixture.tabs.push((tab(8), remote("rig", "alpha"), false));
    let row = fixture
        .view()
        .rows
        .into_iter()
        .find(|row| row.key == RowKey::Session(remote("rig", "alpha")))
        .unwrap();
    assert_eq!(row.verb, "Switch to tab");
    assert_eq!(row.tab, Some(tab(8)));
    assert!(matches!(
        row.host,
        Some(HostChip::Remote { offline: true, .. })
    ));
}

#[test]
fn offline_offer_rows_on_a_host_this_computer_can_wake_offer_wake() {
    let mut fixture = Fixture::new();
    let mut running = fixture.catalog.sessions[0].clone();
    running.session = remote("rig", "alpha");
    running.live = true;
    let mut offer = fixture.catalog.sessions[0].clone();
    offer.session = remote("rig", "alpha-1");
    offer.live = false;
    offer.host_offer = true;
    fixture.catalog.sessions.extend([running, offer]);
    fixture.search("rig");
    assert_eq!(
        fixture.rows(),
        [
            "Sessions: alpha (rig, offline) -> Attach",
            "Start new: New alpha-1 (rig, offline) -> Offline",
            "Hosts: rig -> Retry",
        ]
    );

    fixture.host_wake_offers = vec![(host("rig"), HostWakeOffer::Wake { last: None })];
    assert_eq!(
        fixture.rows(),
        [
            "Sessions: alpha (rig, offline) -> Attach",
            "Start new: New alpha-1 (rig, offline) -> Wake rig",
            "Hosts: rig -> Wake",
        ],
        "a session the host last ran still opens its tab, whose card offers Wake"
    );
    fixture.select("New alpha-1");
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::WakeHost(host("rig")))
    );

    fixture.host_wake_offers = vec![(
        host("rig"),
        HostWakeOffer::Waking("Waking rig… usually about 30 s".to_owned()),
    )];
    assert_eq!(
        fixture.rows()[1],
        "Start new: New alpha-1 (rig, offline) -> Waking…"
    );

    fixture.host_wake_offers = vec![(
        host("rig"),
        HostWakeOffer::Refused(
            "This computer isn't on rig's home network, so it can't wake it.".to_owned(),
        ),
    )];
    assert_eq!(
        fixture.rows()[1],
        "Start new: New alpha-1 (rig, offline) -> Offline",
        "a host this computer cannot wake keeps its rows"
    );
}

#[test]
fn the_hosts_pages_enter_hint_says_what_the_selected_host_row_does() {
    let mut fixture = Fixture::new();
    fixture.host_wake_offers = vec![(host("rig"), HostWakeOffer::Wake { last: None })];
    fixture.open(PalettePage::Hosts, SessionsScope::Every);
    let enter = |fixture: &Fixture| fixture.view().footer[0].label.clone();
    fixture.select("rig");
    assert_eq!(enter(&fixture), "wake");
    fixture.select("notebook");
    assert_eq!(enter(&fixture), "retry");
}

#[test]
fn host_diagnostics_separate_agent_watch_failures_from_session_availability() {
    let mut fixture = Fixture::new();
    fixture
        .remote_agents
        .push(mimux_models::agents::RemoteHostAgents {
            host: host("notebook"),
            connection: mimux_models::RemoteHostConnection::default(),
            observation: mimux_models::agents::RemoteHostAgentsObservation::Unreachable(
                "watch failed".to_owned(),
            ),
        });
    fixture.open(PalettePage::Hosts, SessionsScope::Every);
    fixture.command(PaletteCommand::ToggleHostDiagnostics);
    let row = &fixture.view().rows[0];
    assert!(row.detail.text.starts_with("Online"));
    assert!(row.detail.text.contains("Sessions: Host is responding."));
    assert!(row.detail.text.contains("Agents: watch failed"));
}

#[test]
fn hosts_command_opens_every_configured_hosts_status() {
    let mut fixture = Fixture::new();
    fixture.search("Hosts");
    assert_eq!(fixture.command(PaletteCommand::Activate), None);
    assert_eq!(fixture.view().page, PalettePage::Hosts);
    assert_eq!(fixture.view().rows.len(), 2);
    assert_eq!(fixture.command(PaletteCommand::Dismiss), None);
    assert_eq!(fixture.view().page, PalettePage::Sessions);
}

#[test]
fn offers_do_not_cycle_to_dormant_hosts() {
    let mut fixture = Fixture::new();
    fixture.select("New beta");
    fixture.command(PaletteCommand::Down);
    fixture.command(PaletteCommand::Down);
    let row = fixture.view().selected_row().unwrap().clone();
    assert_eq!(row.key, RowKey::Session(remote("notebook", "beta")));
    assert!(matches!(
        row.host,
        Some(HostChip::Remote { cycles: false, .. })
    ));
    fixture.command(PaletteCommand::CycleHost { forward: true });
    assert_eq!(fixture.view().selected_row().unwrap().key, row.key);
}

#[test]
fn filtering_the_best_offline_match_selects_the_next_closest_available_result() {
    let mut fixture = Fixture::new();
    let mut stale = fixture.catalog.sessions[0].clone();
    stale.session = remote("rig", "bet");
    stale.project = project_id("BET");
    stale.project_name = ProjectName::try_new("beta project".to_owned()).unwrap();
    fixture.catalog.sessions.push(stale);
    fixture.search("bet");
    assert_eq!(fixture.view().rows[0].key, RowKey::Session(local("beta-1")));
    assert_eq!(
        fixture.view().selected_row().unwrap().key,
        RowKey::Session(local("beta"))
    );
}

#[test]
fn a_disappearing_host_offer_selects_the_matching_local_session() {
    let mut fixture = Fixture::new();
    fixture.palette.selected = Some(RowKey::Session(remote("notebook", "beta")));
    fixture
        .catalog
        .sessions
        .retain(|entry| entry.session.host() != Some(&host("notebook")));
    let row = fixture.view().selected_row().unwrap().clone();
    assert_eq!(row.key, RowKey::Session(local("beta")));
    assert_eq!(row.verb, "Start session");
}

#[test]
fn refreshing_says_the_hosts_were_asked() {
    let mut fixture = Fixture::new();
    assert_eq!(
        fixture.command(PaletteCommand::Refresh),
        Some(PaletteEffect::Refresh)
    );
    assert!(matches!(fixture.view().notice, Some(Notice::Hint(_))));
}

#[test]
fn a_host_that_announced_its_sleep_says_why_and_for_how_long() {
    let mut fixture = Fixture::new();
    let now = crate::window_shell::agents::current_agent_time()
        .unix_micros()
        .div_euclid(1_000);
    let minutes_ago =
        |minutes: i64| mimux_models::RemoteHostTime::from_unix_millis(now - minutes * 60_000);
    let mut connection = mimux_models::RemoteHostConnection::default();
    connection.observe_success(minutes_ago(15));
    connection.observe_power_change(mimux_models::RemoteHostPowerChange {
        kind: mimux_models::RemoteHostPowerChangeKind::Down(
            mimux_models::RemoteHostPowerDown::Sleep(mimux_models::RemoteHostSleepReason::Idle),
        ),
        at: minutes_ago(14),
    });
    let rig = fixture
        .catalog
        .remote_hosts
        .iter_mut()
        .find(|state| state.host == host("rig"))
        .unwrap();
    rig.connection = connection;
    rig.listing = RemoteHostListing::Unreachable {
        cause: mimux_models::RemoteHostUnavailableCause::WentToSleep {
            reason: mimux_models::RemoteHostSleepReason::Idle,
        },
        reason: "rig announced it is going to sleep".to_owned(),
        last_known_sessions: Vec::new(),
    };
    fixture.search("rig");
    assert_eq!(
        fixture.view().selected_row().unwrap().detail.text,
        "Went to sleep 14m ago (idle) · Last reached 15m ago"
    );
}
