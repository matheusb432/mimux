//! Which requests the relay serves: those addressed to the phone by its tailnet address or a
//! tailnet name, which a page another site serves cannot make its own by pointing a name of its own
//! at the phone; wakes only from the page's own origin; and WebTransport sessions only from the
//! app's pages.

use std::net::SocketAddrV4;

use mimux_models::connections::ConnectionOrigin;

/// Why the relay turned a request away.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccessRefusal {
    /// The request names a host other than the phone's tailnet address or a tailnet name, on
    /// another port, or none.
    Host,
    /// A wake that did not come from a page the relay served at the request's own host, or a
    /// session from a page the relay does not admit.
    Origin,
}

/// The pages whose WebTransport sessions the relay admits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PageOrigins {
    /// These pages alone.
    Listed(Vec<ConnectionOrigin>),
    /// Any page served over HTTPS at a name under `ts.net`, as Tailscale serves the app.
    TailnetHttps,
}

/// Lets a request through when its `Host` is the address the relay listens at, or a tailnet name at
/// its port: a name of one label, as Tailscale's short names are, or one under `ts.net`.
pub fn check_host(host: Option<&str>, listen: SocketAddrV4) -> Result<(), AccessRefusal> {
    let host = host.ok_or(AccessRefusal::Host)?;
    let (name, port) = host.rsplit_once(':').ok_or(AccessRefusal::Host)?;
    if port.parse::<u16>().ok() != Some(listen.port()) {
        return Err(AccessRefusal::Host);
    }
    if name == listen.ip().to_string() || is_tailnet_name(name) {
        Ok(())
    } else {
        Err(AccessRefusal::Host)
    }
}

/// Lets a wake through when its `Origin` is the request's own host over plain HTTP, as a request
/// the relay's page sends carries; a browser adds `Origin` to every such request.
pub fn check_wake_origin(host: Option<&str>, origin: Option<&str>) -> Result<(), AccessRefusal> {
    let (Some(host), Some(origin)) = (host, origin) else {
        return Err(AccessRefusal::Origin);
    };
    match origin.strip_prefix("http://") {
        Some(origin_host) if origin_host.eq_ignore_ascii_case(host) => Ok(()),
        _ => Err(AccessRefusal::Origin),
    }
}

/// Lets a session through when its `Origin` is one of the `admitted` pages; a browser adds
/// `Origin` to every WebTransport session a page opens.
pub fn check_page_origin(
    origin: Option<&str>,
    admitted: &PageOrigins,
) -> Result<(), AccessRefusal> {
    let origin = origin
        .and_then(|origin| ConnectionOrigin::parse(origin).ok())
        .ok_or(AccessRefusal::Origin)?;
    let is_admitted = match admitted {
        PageOrigins::Listed(origins) => origins.contains(&origin),
        PageOrigins::TailnetHttps => {
            origin.is_secure()
                && origin
                    .domain()
                    .is_some_and(|name| name.ends_with(".ts.net") && is_tailnet_name(name))
        }
    };
    if is_admitted {
        Ok(())
    } else {
        Err(AccessRefusal::Origin)
    }
}

fn is_tailnet_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let labels_valid = name.split('.').all(|label| {
        !label.is_empty()
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    });
    let single_label = !name.contains('.') && !name.bytes().all(|byte| byte.is_ascii_digit());
    labels_valid && (single_label || name.ends_with(".ts.net"))
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddrV4};

    use mimux_models::connections::ConnectionOrigin;

    use super::{AccessRefusal, PageOrigins, check_host, check_page_origin, check_wake_origin};

    const LISTEN: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(100, 64, 0, 12), 7979);

    #[test]
    fn the_phone_answers_at_its_tailnet_address_and_names_on_its_port_only() {
        for host in [
            "100.64.0.12:7979",
            "home-phone:7979",
            "home-phone.tail1234.ts.net:7979",
            "Home-Phone.Tail1234.TS.NET:7979",
        ] {
            assert_eq!(check_host(Some(host), LISTEN), Ok(()), "{host}");
        }
        for host in [
            "100.64.0.12",
            "100.64.0.12:80",
            "192.0.2.146:7979",
            "evil.example:7979",
            "home-phone.evil.example:7979",
            "ts.net.evil.example:7979",
            "[::1]:7979",
            "1234:7979",
            ":7979",
            "",
        ] {
            assert_eq!(
                check_host(Some(host), LISTEN),
                Err(AccessRefusal::Host),
                "{host}"
            );
        }
        assert_eq!(check_host(None, LISTEN), Err(AccessRefusal::Host));
    }

    #[test]
    fn a_wake_comes_only_from_the_page_at_the_requests_own_host() {
        let host = Some("100.64.0.12:7979");
        assert_eq!(
            check_wake_origin(host, Some("http://100.64.0.12:7979")),
            Ok(())
        );
        assert_eq!(
            check_wake_origin(
                Some("home-phone:7979"),
                Some("http://Home-Phone:7979")
            ),
            Ok(())
        );
        for origin in [
            Some("https://100.64.0.12:7979"),
            Some("http://evil.example"),
            Some("http://home-phone:7979"),
            Some("null"),
            None,
        ] {
            assert_eq!(
                check_wake_origin(host, origin),
                Err(AccessRefusal::Origin),
                "{origin:?}"
            );
        }
        assert_eq!(
            check_wake_origin(None, Some("http://100.64.0.12:7979")),
            Err(AccessRefusal::Origin)
        );
    }

    #[test]
    fn a_session_comes_only_from_a_listed_page_or_without_a_list_from_one_tailscale_serves() {
        let listed = PageOrigins::Listed(vec![
            ConnectionOrigin::parse("https://desk.tail1234.ts.net").unwrap(),
            ConnectionOrigin::parse("http://127.0.0.1:4173").unwrap(),
        ]);
        for origin in [
            "https://desk.tail1234.ts.net",
            "https://DESK.tail1234.ts.net:443",
            "http://127.0.0.1:4173",
        ] {
            assert_eq!(check_page_origin(Some(origin), &listed), Ok(()), "{origin}");
        }
        for origin in [
            Some("https://notebook.tail1234.ts.net"),
            Some("http://desk.tail1234.ts.net"),
            Some("http://127.0.0.1:4174"),
            Some("null"),
            None,
        ] {
            assert_eq!(
                check_page_origin(origin, &listed),
                Err(AccessRefusal::Origin),
                "{origin:?}"
            );
        }

        let tailnet = PageOrigins::TailnetHttps;
        for origin in [
            "https://notebook.tail1234.ts.net",
            "https://notebook.tail1234.ts.net:8443",
        ] {
            assert_eq!(
                check_page_origin(Some(origin), &tailnet),
                Ok(()),
                "{origin}"
            );
        }
        for origin in [
            "http://notebook.tail1234.ts.net",
            "https://ts.net",
            "https://ts.net.evil.example",
            "https://notebook.tail1234.ts.net.evil.example",
            "https://home-phone",
            "https://100.64.0.12",
        ] {
            assert_eq!(
                check_page_origin(Some(origin), &tailnet),
                Err(AccessRefusal::Origin),
                "{origin}"
            );
        }
    }
}
