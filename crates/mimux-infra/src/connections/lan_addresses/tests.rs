use super::default_interface_from_routes;

#[test]
fn default_route_prefers_the_lowest_metric_without_treating_container_routes_as_defaults() {
    let routes = "Iface Destination Gateway Flags RefCnt Use Metric Mask
docker0 000011AC 00000000 0001 0 0 0 0000FFFF
wlan0 00000000 010200C0 0003 0 0 600 00000000
eth0 00000000 010200C0 0003 0 0 100 00000000";
    assert_eq!(default_interface_from_routes(routes), Some("eth0"));
}

#[test]
fn unavailable_and_malformed_default_routes_do_not_select_an_interface() {
    let routes = "down0 00000000 010200C0 0002 0 0 0 00000000
invalid0 00000000 010200C0 0003 0 0 bad 00000000
truncated0 00000000
docker0 000011AC 00000000 0001 0 0 0 0000FFFF";
    assert_eq!(default_interface_from_routes(routes), None);
}
