//! Where the program may send a request to an external service: only `https`, and only to a public
//! address. An administrator writes the URL, but the server that calls it stands inside the network
//! of the company: without this check a URL could make it talk to a router, a database or the
//! metadata service of a cloud.
//!
//! * [`ServiceUrl::parse`] refuses what is wrong in the text itself: another scheme, a login in the
//!   URL, an address literal that is not public.
//! * [`PublicOnly`] resolves the name of every connection and refuses it unless **every** address
//!   is public. The connection goes to the addresses it returned, so a name whose answer changes
//!   between the check and the connection gains nothing.
//! * A redirect is never followed (`super::door`), so it cannot lead anywhere.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

/// The longest URL.
const MAX_URL: usize = 500;

/// A checked URL of a service.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(transparent)]
pub struct ServiceUrl(String);

impl ServiceUrl {
    /// The URL of `text`, or why it is refused.
    pub fn parse(text: &str) -> Result<ServiceUrl, String> {
        let text = text.trim();
        if text.len() > MAX_URL {
            return Err(format!("Адреса — не довша за {MAX_URL} символів"));
        }
        let bad = || "Адреса для повідомлень має вигляд https://сервер/шлях".to_string();
        let uri: Uri = text.parse().map_err(|_| bad())?;
        if uri.scheme_str() != Some("https") {
            return Err("Адреса для повідомлень має починатися з https://".into());
        }
        let authority = uri.authority().ok_or_else(bad)?;
        if authority.as_str().contains('@') {
            return Err("Адреса для повідомлень не може містити логін чи пароль".into());
        }
        let host = authority.host();
        if host.is_empty() {
            return Err(bad());
        }
        let literal = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = literal.parse::<IpAddr>()
            && !is_public(ip)
        {
            return Err(LOCAL.into());
        }
        Ok(ServiceUrl(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The refusal of an address that is not public.
pub const LOCAL: &str =
    "Адреса для повідомлень веде в локальну мережу: дозволено лише адреси в інтернеті";

/// Whether `ip` is an address of the public internet. The networks reserved for anything else are
/// refused (the IANA special-purpose registries), and so is an IPv6 address that carries a refused
/// IPv4 one.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let reserved = match (a, b, c) {
        // «this network», private, loopback, link-local (the metadata service of a cloud)
        (0 | 10 | 127, _, _) | (169, 254, _) | (192, 168, _) => true,
        (172, b, _) => (16..32).contains(&b),
        // shared addresses of a provider (RFC 6598)
        (100, b, _) => (64..128).contains(&b),
        // protocol assignments, documentation, 6to4 relays, benchmarks
        (192, 0, 0 | 2) | (192, 88, 99) | (198, 51, 100) | (203, 0, 113) => true,
        (198, 18 | 19, _) => true,
        // multicast, reserved, broadcast
        _ => a >= 224,
    };
    !reserved
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let [s0, s1, s2, s3, s4, s5, s6, s7] = ip.segments();
    let v4 = |hi: u16, lo: u16| {
        let [a, b] = hi.to_be_bytes();
        let [c, d] = lo.to_be_bytes();
        is_public_v4(Ipv4Addr::new(a, b, c, d))
    };
    match (s0, s1) {
        // an IPv4 address in IPv6 (`::ffff:a.b.c.d`), a translated one (NAT64), 6to4
        (0, 0) if (s2, s3, s4, s5) == (0, 0, 0, 0xffff) => v4(s6, s7),
        (0x64, 0xff9b) if (s2, s3, s4, s5) == (0, 0, 0, 0) => v4(s6, s7),
        (0x2002, _) => v4(s1, s2),
        // Teredo and the other protocol assignments (2001::/23), documentation
        (0x2001, s1) => s1 >= 0x200 && s1 != 0xdb8,
        (0x3fff, s1) => s1 >= 0x1000,
        // Only 2000::/3 is given out as the public internet: this refuses the loopback, the
        // unique local, the link-local and the multicast addresses.
        _ => (0x2000..0x4000).contains(&s0),
    }
}

/// The resolver of the requests to the services: the system one, whose answer is refused unless
/// all its addresses are public.
#[derive(Debug, Default)]
pub struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(
        &self,
        uri: &Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        if found.iter().all(|a| is_public(a.ip())) {
            Ok(found)
        } else {
            Err(refused())
        }
    }
}

/// The error of [`PublicOnly`]; [`is_refused`] recognizes it.
fn refused() -> ureq::Error {
    ureq::Error::Other(Box::new(NotPublic))
}

/// Whether `e` is the refusal of an address that is not public.
pub fn is_refused(e: &ureq::Error) -> bool {
    matches!(e, ureq::Error::Other(inner) if inner.is::<NotPublic>())
}

#[derive(Debug)]
struct NotPublic;

impl std::fmt::Display for NotPublic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(LOCAL)
    }
}

impl std::error::Error for NotPublic {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_of_a_local_network_are_not_public() {
        for ip in [
            "0.0.0.0",
            "10.1.2.3",
            "100.64.0.1",
            "127.0.0.1",
            "127.255.255.254",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.1",
            "192.0.2.1",
            "192.88.99.1",
            "192.168.1.1",
            "198.18.0.1",
            "198.51.100.7",
            "203.0.113.9",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "::127.0.0.1",
            "64:ff9b::a00:1",
            "64:ff9b:1::1",
            "2002:7f00:1::1",
            "2002:c0a8:101::1",
            "2001::1",
            "2001:db8::1",
            "3fff::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn addresses_of_the_internet_are_public() {
        for ip in [
            "1.1.1.1",
            "100.63.255.255",
            "100.128.0.1",
            "172.15.0.1",
            "172.32.0.1",
            "193.0.0.1",
            "223.255.255.254",
            "2606:4700:4700::1111",
            "2a00:1450::1",
            "::ffff:1.1.1.1",
            "64:ff9b::101:101",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_url_is_https_without_a_login_to_a_public_place() {
        for good in [
            "https://crm.example.com/hook",
            "https://crm.example.com:8443/a?b=1",
            "https://1.1.1.1/",
            " https://crm.example.com ",
        ] {
            ServiceUrl::parse(good).unwrap_or_else(|e| panic!("{good}: {e}"));
        }
        for bad in [
            "",
            "crm.example.com",
            "http://crm.example.com/hook",
            "ftp://crm.example.com",
            "file:///etc/passwd",
            "https://user:pass@crm.example.com",
            "https://user@127.0.0.1/",
            "https://127.0.0.1/",
            "https://[::1]:8443/",
            "https://[::ffff:10.0.0.1]/",
            "https://192.168.1.1/hook",
            "https://169.254.169.254/latest/meta-data",
            "https:///hook",
        ] {
            assert!(ServiceUrl::parse(bad).is_err(), "{bad}");
        }
        let long = format!("https://crm.example.com/{}", "a".repeat(500));
        assert!(ServiceUrl::parse(&long).is_err());
    }

    /// A name that resolves to this computer is refused when the connection is made: the text of
    /// the URL says nothing about it (`localhost` resolves without a network).
    #[test]
    fn a_name_of_a_local_address_is_refused_by_the_resolver() {
        let agent = ureq::Agent::with_parts(
            crate::https::agent_config().build(),
            ureq::unversioned::transport::DefaultConnector::default(),
            PublicOnly::default(),
        );
        for url in [
            "https://localhost:9/",
            "https://2130706433/",
            "https://0x7f.1/",
        ] {
            let e = agent.get(url).call().unwrap_err();
            assert!(
                is_refused(&e) || matches!(e, ureq::Error::Io(_) | ureq::Error::HostNotFound),
                "{url}: {e}"
            );
        }
        let e = agent.get("https://localhost:9/").call().unwrap_err();
        assert!(is_refused(&e), "{e}");
    }
}
