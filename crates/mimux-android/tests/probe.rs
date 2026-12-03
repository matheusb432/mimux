//! The look for a computer against real sockets on this machine.

use std::{net::TcpListener, time::Duration};

use mimux_android::{Reach, probe};
use mimux_models::phone_computer_list::PhoneComputer;
use mimux_wire::phone_computer_list::phone_computer_list_from_toml;

const TIMEOUT: Duration = Duration::from_secs(2);

/// A listed computer at these addresses.
fn computer_at(addresses: &[&str]) -> anyhow::Result<PhoneComputer> {
    let addresses = addresses
        .iter()
        .map(|address| format!("{address:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    let list = phone_computer_list_from_toml(&format!(
        "[[computers]]\nname = \"desk\"\nmac = \"02:00:00:00:00:0a\"\nhome_gateway_mac = \"02:00:00:00:00:01\"\naddresses = [{addresses}]\n"
    ))?;
    Ok(list.computers()[0].clone())
}

#[test]
fn a_computer_answers_when_its_port_accepts_or_refuses() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let open = listener.local_addr().unwrap().port();
    let computer = computer_at(&["127.0.0.1"]).unwrap();
    assert_eq!(probe(&computer.addresses, open, TIMEOUT), Reach::Answered);

    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert_eq!(
        probe(&computer.addresses, closed, TIMEOUT),
        Reach::Answered,
        "a refusal comes from a running machine"
    );
}

#[test]
fn a_name_that_does_not_resolve_leaves_the_computer_unknown() {
    let computer = computer_at(&["desk.invalid"]).unwrap();
    assert_eq!(probe(&computer.addresses, 22, TIMEOUT), Reach::Inconclusive);
}
