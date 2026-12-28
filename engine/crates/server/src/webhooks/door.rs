//! The only way out of the program to an external service: one signed `POST`, with a limit of time
//! and of size, to a public `https` address ([`super::address`]).
//!
//! [`Door::post`] begins by refusing a call from inside a transaction
//! (`engine::ext::outbound`), so neither a posting nor a step of the closing can reach a service,
//! whatever code asks. Nothing else in the workspace builds a request to a service.
//!
//! **The signature.** `X-Chekchek-Signature: v1=<hex>` is HMAC-SHA256 of
//! `<X-Chekchek-Timestamp>.<body>` with the secret of the service (the text as shown, UTF-8). The
//! timestamp (seconds of the Unix epoch) is signed, so a service refuses an old request that
//! somebody repeats.

use std::time::Duration;

use engine::ext::outbound;
use ureq::unversioned::transport::DefaultConnector;

use super::address::{LOCAL, PublicOnly, ServiceUrl, is_refused};

/// The longest wait for the whole request: the name, the connection, the answer.
pub const TIME_LIMIT: Duration = Duration::from_secs(10);
/// The largest answer read.
pub const MAX_ANSWER: u64 = 1024 * 1024;
/// The largest body sent.
pub const MAX_BODY: usize = 4 * 1024 * 1024;

pub const TIMESTAMP: &str = "X-Chekchek-Timestamp";
pub const SIGNATURE: &str = "X-Chekchek-Signature";

/// Why a request brought no usable answer: the text for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(transparent)]
pub struct Failure(pub String);

/// The signature of `body` sent at `timestamp`.
pub fn sign(secret: &str, timestamp: u64, body: &[u8]) -> String {
    let mut message = format!("{timestamp}.").into_bytes();
    message.extend_from_slice(body);
    let tag = channel::hmac_sha256(secret.as_bytes(), &message);
    let hex: String = tag.iter().map(|b| format!("{b:02x}")).collect();
    format!("v1={hex}")
}

/// Sends requests to the services.
#[derive(Debug)]
pub struct Door {
    agent: ureq::Agent,
    /// A test sends to its own server on this computer, without TLS.
    #[cfg(any(test, feature = "test-clock"))]
    plain: bool,
}

impl Default for Door {
    fn default() -> Door {
        Door {
            agent: ureq::Agent::with_parts(
                config().https_only(true).build(),
                DefaultConnector::default(),
                PublicOnly::default(),
            ),
            #[cfg(any(test, feature = "test-clock"))]
            plain: false,
        }
    }
}

/// The limits of every request: no redirect, no proxy of the environment (it would resolve the
/// name itself), one time limit for all of it.
fn config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    crate::https::agent_config()
        .proxy(None)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .timeout_global(Some(TIME_LIMIT))
        .user_agent(concat!("chekchek/", env!("CARGO_PKG_VERSION")))
}

impl Door {
    /// A door of a test: every name leads to `to` on this computer, without TLS, within `limit`.
    #[cfg(any(test, feature = "test-clock"))]
    pub fn to_test_server(to: std::net::SocketAddr, limit: Duration) -> Door {
        Door {
            agent: ureq::Agent::with_parts(
                config().timeout_global(Some(limit)).build(),
                DefaultConnector::default(),
                test_door::Fixed(to),
            ),
            plain: true,
        }
    }

    #[cfg(any(test, feature = "test-clock"))]
    fn address(&self, url: &ServiceUrl) -> String {
        if self.plain {
            url.as_str().replacen("https://", "http://", 1)
        } else {
            url.as_str().to_string()
        }
    }

    #[cfg(not(any(test, feature = "test-clock")))]
    #[expect(clippy::unused_self, reason = "the door of a test has its own address")]
    fn address(&self, url: &ServiceUrl) -> String {
        url.as_str().to_string()
    }

    /// Sends `body` signed with `secret` at `now` and returns the body of a 2xx answer. An
    /// `Err(engine::Error)` is a defect of the program (a call from a transaction).
    pub fn post(
        &self,
        url: &ServiceUrl,
        secret: &str,
        now: u64,
        body: &[u8],
    ) -> Result<Result<Vec<u8>, Failure>, engine::Error> {
        outbound::refuse_inside_transaction()?;
        Ok(self.send(url, secret, now, body))
    }

    fn send(
        &self,
        url: &ServiceUrl,
        secret: &str,
        now: u64,
        body: &[u8],
    ) -> Result<Vec<u8>, Failure> {
        if body.len() > MAX_BODY {
            return Err(Failure("дані завеликі для сервісу".into()));
        }
        let mut response = self
            .agent
            .post(self.address(url))
            .header("Content-Type", "application/json; charset=utf-8")
            .header("Accept", "application/json")
            .header(TIMESTAMP, now.to_string())
            .header(SIGNATURE, sign(secret, now, body))
            .send(body)
            .map_err(|e| failure(&e))?;
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            return Err(Failure(format!(
                "сервіс перенаправляє на іншу адресу ({status}): вкажіть остаточну адресу"
            )));
        }
        if !(200..300).contains(&status) {
            let hint = match status {
                401 | 403 => ": звірте секрет підпису в сервісі",
                _ => "",
            };
            return Err(Failure(format!("сервіс відповів {status}{hint}")));
        }
        response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_vec()
            .map_err(|e| failure(&e))
    }
}

/// The text of a transport error. It names no address the name resolved to.
fn failure(e: &ureq::Error) -> Failure {
    use ureq::Error;

    let text = if is_refused(e) {
        LOCAL
    } else if matches!(e, Error::Timeout(_)) {
        "сервіс не відповів вчасно"
    } else if matches!(e, Error::HostNotFound) {
        "адресу сервісу не знайдено"
    } else if matches!(e, Error::BodyExceedsLimit(_)) {
        "відповідь сервісу завелика"
    } else if matches!(e, Error::Tls(_) | Error::Rustls(_)) {
        "сертифікат сервісу не пройшов перевірку"
    } else {
        "з'єднання із сервісом не вдалося"
    };
    Failure(text.into())
}

/// The resolver of [`Door::to_test_server`].
#[cfg(any(test, feature = "test-clock"))]
mod test_door {
    use std::net::SocketAddr;

    use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
    use ureq::unversioned::transport::NextTimeout;

    #[derive(Debug)]
    pub(super) struct Fixed(pub(super) SocketAddr);

    impl Resolver for Fixed {
        fn resolve(
            &self,
            _uri: &ureq::http::Uri,
            _config: &ureq::config::Config,
            _timeout: NextTimeout,
        ) -> Result<ResolvedSocketAddrs, ureq::Error> {
            let mut out = self.empty();
            out.push(self.0);
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::{SocketAddr, TcpListener};

    use super::*;

    /// A server that answers one request with `answer` after `wait` and returns what it got.
    fn once(answer: String, wait: Duration) -> (SocketAddr, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_millis(300)))
                .unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = s.read(&mut buf) {
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            std::thread::sleep(wait);
            // The client may have gone (a time limit): then nobody reads the answer.
            drop(s.write_all(answer.as_bytes()));
            String::from_utf8(got).unwrap()
        });
        (at, handle)
    }

    fn url() -> ServiceUrl {
        ServiceUrl::parse("https://crm.example.com/hook").unwrap()
    }

    fn answer(status: &str, more: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn a_request_carries_the_signature_of_its_time_and_body() {
        let (at, server) = once(answer("200 OK", "", "{}"), Duration::ZERO);
        let door = Door::to_test_server(at, LONG);
        let got = door
            .post(&url(), "whs_1", 1_798_000_000, b"{\"seq\":7}")
            .unwrap();
        assert_eq!(got.unwrap(), b"{}");
        let request = server.join().unwrap().to_lowercase();
        assert!(request.starts_with("post /hook http/1.1"), "{request}");
        assert!(
            request.contains("x-chekchek-timestamp: 1798000000"),
            "{request}"
        );
        let expected = sign("whs_1", 1_798_000_000, b"{\"seq\":7}");
        assert!(
            request.contains(&format!("x-chekchek-signature: {expected}")),
            "{request}"
        );
        assert!(request.ends_with("{\"seq\":7}"), "{request}");
    }

    /// Computed apart from the program:
    /// `printf '1798000000.{"seq":7}' | openssl dgst -sha256 -hmac whs_1`.
    #[test]
    fn the_signature_is_hmac_sha256_of_the_time_and_the_body() {
        assert_eq!(
            sign("whs_1", 1_798_000_000, b"{\"seq\":7}"),
            "v1=0c933f20654032677bbbb5180d21124eea68c6379dfd792fcb07f03f65da0dac"
        );
        let s = |secret: &str, at: u64, body: &[u8]| sign(secret, at, body);
        let of = s("whs_1", 1_798_000_000, b"{}");
        assert_ne!(of, s("whs_2", 1_798_000_000, b"{}"));
        assert_ne!(of, s("whs_1", 1_798_000_001, b"{}"));
        assert_ne!(of, s("whs_1", 1_798_000_000, b"{ }"));
    }

    #[test]
    fn a_redirect_is_not_followed() {
        let to = answer("302 Found", "Location: http://127.0.0.1:9/\r\n", "");
        let (at, server) = once(to, Duration::ZERO);
        let got = Door::to_test_server(at, LONG)
            .post(&url(), "s", 1, b"{}")
            .unwrap();
        assert!(got.unwrap_err().0.contains("перенаправляє"));
        server.join().unwrap();
    }

    #[test]
    fn a_failed_a_slow_and_a_large_answer_are_refused() {
        let (at, server) = once(answer("500 Oops", "", "boom"), Duration::ZERO);
        let got = Door::to_test_server(at, LONG)
            .post(&url(), "s", 1, b"{}")
            .unwrap();
        assert_eq!(got, Err(Failure("сервіс відповів 500".into())));
        server.join().unwrap();

        let (at, server) = once(answer("200 OK", "", "{}"), Duration::from_secs(2));
        let limit = Duration::from_millis(700);
        let got = Door::to_test_server(at, limit)
            .post(&url(), "s", 1, b"{}")
            .unwrap();
        assert_eq!(got, Err(Failure("сервіс не відповів вчасно".into())));
        server.join().unwrap();

        let large = "x".repeat(usize::try_from(MAX_ANSWER).unwrap() + 10);
        let (at, server) = once(answer("200 OK", "", &large), Duration::ZERO);
        let got = Door::to_test_server(at, LONG)
            .post(&url(), "s", 1, b"{}")
            .unwrap();
        assert_eq!(got, Err(Failure("відповідь сервісу завелика".into())));
        server.join().unwrap();

        let body = vec![b' '; MAX_BODY + 1];
        let nowhere: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let got = Door::to_test_server(nowhere, LONG)
            .post(&url(), "s", 1, &body)
            .unwrap();
        assert!(got.is_err());
    }

    /// The door of the program itself never reaches this computer, by a name either.
    #[test]
    fn the_door_of_the_program_does_not_open_to_this_computer() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = ServiceUrl::parse(&format!("https://localhost:{port}/")).unwrap();
        let got = Door::default().post(&url, "s", 1, b"{}").unwrap();
        assert_eq!(got, Err(Failure(LOCAL.into())));
        assert!(listener.accept().is_err(), "nobody connected");
    }
}
