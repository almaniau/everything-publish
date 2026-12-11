//! Loopback redirect listener (RFC 8252 section 7.3), hardened per PLAN.md section 7.2:
//! binds 127.0.0.1 only, exact `/callback` path, `Host` must be `127.0.0.1:<port>` (or
//! `localhost:<port>` when the redirect URI names localhost; DNS rebinding defense), first request with a valid `state` wins and the listener closes
//! (no replay), overall timeout, bad requests counted and capped, and a static response
//! page that reflects nothing and is never cached.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Semaphore};
use tokio::task::JoinSet;
/// Re-exported so the app shell needs no direct tokio-util dependency.
pub use tokio_util::sync::CancellationToken;

use super::state::ExpectedState;
use crate::secrets::SecretString;

pub const CALLBACK_PATH: &str = "/callback";
const MAX_REQUEST_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirectPort {
    Random,
    Fixed(u16),
}

/// The host name in the redirect URI. The listener always binds 127.0.0.1; `Localhost` is for
/// platforms that only accept `http://localhost` redirects (Meta in Development mode). The
/// browser's `Host` header must match the name used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoopbackHost {
    #[default]
    Ip,
    Localhost,
}

impl LoopbackHost {
    pub fn as_str(self) -> &'static str {
        match self {
            LoopbackHost::Ip => "127.0.0.1",
            LoopbackHost::Localhost => "localhost",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoopbackConfig {
    pub timeout: Duration,
    pub read_timeout: Duration,
    pub max_bad_requests: u32,
}

impl Default for LoopbackConfig {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(300),
            read_timeout: Duration::from_secs(5),
            max_bad_requests: 10,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LoopbackError {
    #[error("port {0} is already in use. Close the program using it or pick another port in Settings.")]
    PortInUse(u16),
    #[error("could not open the sign-in listener: {0}")]
    Bind(String),
    #[error("sign-in timed out. Try again.")]
    Timeout,
    #[error("sign-in was canceled.")]
    Canceled,
    #[error("too many unexpected requests reached the sign-in listener, so it was closed.")]
    TooManyBadRequests,
    #[error("the platform did not grant access ({error}).")]
    Denied { error: String },
}

/// Parameters from a callback whose `state` matched.
#[derive(Debug)]
pub struct CallbackParams {
    pub code: SecretString,
    pub iss: Option<String>,
}

pub struct LoopbackListener {
    listener: TcpListener,
    port: u16,
    host: LoopbackHost,
}

impl LoopbackListener {
    /// Bind with a `localhost` or `127.0.0.1` redirect URI.
    pub async fn bind(port: RedirectPort) -> Result<Self, LoopbackError> {
        Self::bind_named(port, LoopbackHost::Ip).await
    }

    pub async fn bind_named(port: RedirectPort, host: LoopbackHost) -> Result<Self, LoopbackError> {
        let requested = match port {
            RedirectPort::Random => 0,
            RedirectPort::Fixed(n) => n,
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, requested)).await.map_err(|e| {
            if e.kind() == std::io::ErrorKind::AddrInUse {
                LoopbackError::PortInUse(requested)
            } else {
                LoopbackError::Bind(e.to_string())
            }
        })?;
        let port = listener
            .local_addr()
            .map_err(|e| LoopbackError::Bind(e.to_string()))?
            .port();
        Ok(Self { listener, port, host })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn local_addr(&self) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, self.port))
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://{}:{}{CALLBACK_PATH}", self.host.as_str(), self.port)
    }

    /// Wait for the first request carrying the expected `state`. Consumes the listener, so
    /// the port is closed as soon as this returns.
    ///
    /// Connections are read concurrently (browsers open idle pre-connections), each bounded
    /// by `read_timeout`; idle connections are dropped without counting as bad requests.
    pub async fn wait(
        self,
        expected: &ExpectedState,
        cfg: &LoopbackConfig,
        cancel: CancellationToken,
    ) -> Result<CallbackParams, LoopbackError> {
        let host = format!("{}:{}", self.host.as_str(), self.port);
        let (tx, mut rx) = mpsc::channel::<(TcpStream, Parsed)>(MAX_CONNECTIONS);
        let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
        let mut readers = JoinSet::new();
        let deadline = tokio::time::sleep(cfg.timeout);
        tokio::pin!(deadline);
        let mut bad = 0u32;

        loop {
            tokio::select! {
                () = cancel.cancelled() => return Err(LoopbackError::Canceled),
                () = &mut deadline => return Err(LoopbackError::Timeout),
                accepted = self.listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    let Ok(permit) = slots.clone().try_acquire_owned() else { continue };
                    let (tx, read_timeout) = (tx.clone(), cfg.read_timeout);
                    readers.spawn(async move {
                        let _permit = permit;
                        let mut stream = stream;
                        if let Ok(parsed) = tokio::time::timeout(read_timeout, read_request(&mut stream)).await {
                            let _ = tx.send((stream, parsed)).await;
                        }
                    });
                }
                Some((mut stream, parsed)) = rx.recv() => {
                    let verdict = evaluate(parsed, &host, expected);
                    respond(&mut stream, verdict.response()).await;
                    match verdict {
                        Verdict::Accepted(params) => return Ok(params),
                        Verdict::Denied(error) => return Err(LoopbackError::Denied { error }),
                        Verdict::Bad(_) => {
                            bad += 1;
                            if bad >= cfg.max_bad_requests {
                                return Err(LoopbackError::TooManyBadRequests);
                            }
                        }
                    }
                }
            }
        }
    }
}

const MAX_CONNECTIONS: usize = 16;

enum Parsed {
    Request {
        method: String,
        target: String,
        host: Option<String>,
    },
    TooLarge,
    Malformed,
}

async fn read_request(stream: &mut TcpStream) -> Parsed {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        let n = match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return Parsed::Malformed,
            Ok(n) => n,
        };
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_REQUEST_BYTES {
            return Parsed::TooLarge;
        }
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut req = httparse::Request::new(&mut headers);
        match req.parse(&buf) {
            Ok(httparse::Status::Complete(_)) => {
                let host = req
                    .headers
                    .iter()
                    .find(|h| h.name.eq_ignore_ascii_case("host"))
                    .and_then(|h| std::str::from_utf8(h.value).ok())
                    .map(str::to_owned);
                return Parsed::Request {
                    method: req.method.unwrap_or_default().to_owned(),
                    target: req.path.unwrap_or_default().to_owned(),
                    host,
                };
            }
            Ok(httparse::Status::Partial) => continue,
            Err(httparse::Error::TooManyHeaders) => return Parsed::TooLarge,
            Err(_) => return Parsed::Malformed,
        }
    }
}

enum Verdict {
    Accepted(CallbackParams),
    Denied(String),
    Bad(Status),
}

#[derive(Clone, Copy)]
enum Status {
    BadRequest,
    NotFound,
    MethodNotAllowed,
    TooLarge,
}

impl Verdict {
    fn response(&self) -> (&'static str, &'static str) {
        match self {
            Verdict::Accepted(_) => ("200 OK", SUCCESS_PAGE),
            Verdict::Denied(_) => ("200 OK", DENIED_PAGE),
            Verdict::Bad(Status::BadRequest) => ("400 Bad Request", ERROR_PAGE),
            Verdict::Bad(Status::NotFound) => ("404 Not Found", ERROR_PAGE),
            Verdict::Bad(Status::MethodNotAllowed) => ("405 Method Not Allowed", ERROR_PAGE),
            Verdict::Bad(Status::TooLarge) => ("431 Request Header Fields Too Large", ERROR_PAGE),
        }
    }
}

fn evaluate(parsed: Parsed, expected_host: &str, expected: &ExpectedState) -> Verdict {
    let (method, target, host) = match parsed {
        Parsed::Request { method, target, host } => (method, target, host),
        Parsed::TooLarge => return Verdict::Bad(Status::TooLarge),
        Parsed::Malformed => return Verdict::Bad(Status::BadRequest),
    };
    if host.as_deref() != Some(expected_host) {
        return Verdict::Bad(Status::BadRequest);
    }
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    if path != CALLBACK_PATH {
        return Verdict::Bad(Status::NotFound);
    }
    if method != "GET" {
        return Verdict::Bad(Status::MethodNotAllowed);
    }
    let (mut state, mut code, mut iss, mut error) = (None, None, None, None);
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        match k.as_ref() {
            "state" => state = Some(v.into_owned()),
            "code" => code = Some(v.into_owned()),
            "iss" => iss = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            _ => {}
        }
    }
    if !state.is_some_and(|s| expected.matches(&s)) {
        return Verdict::Bad(Status::BadRequest);
    }
    if let Some(error) = error {
        return Verdict::Denied(error);
    }
    match code {
        Some(code) if !code.is_empty() => Verdict::Accepted(CallbackParams {
            code: SecretString::new(code),
            iss,
        }),
        _ => Verdict::Bad(Status::BadRequest),
    }
}

async fn respond(stream: &mut TcpStream, (status, body): (&str, &str)) {
    let response = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Pragma: no-cache\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'\r\n\
         Referrer-Policy: no-referrer\r\n\
         X-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    let write = async {
        stream.write_all(response.as_bytes()).await?;
        stream.shutdown().await
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), write).await;
}

const SUCCESS_PAGE: &str = concat!(
    "<!doctype html><meta charset=utf-8><title>Fanout</title>",
    "<style>body{font:16px system-ui,sans-serif;max-width:32rem;margin:4rem auto;padding:0 1rem}</style>",
    "<h1>Signed in</h1><p>You can close this tab and return to Fanout.</p>"
);
const DENIED_PAGE: &str = concat!(
    "<!doctype html><meta charset=utf-8><title>Fanout</title>",
    "<style>body{font:16px system-ui,sans-serif;max-width:32rem;margin:4rem auto;padding:0 1rem}</style>",
    "<h1>Sign-in canceled</h1><p>You can close this tab and return to Fanout.</p>"
);
const ERROR_PAGE: &str = concat!(
    "<!doctype html><meta charset=utf-8><title>Fanout</title>",
    "<style>body{font:16px system-ui,sans-serif;max-width:32rem;margin:4rem auto;padding:0 1rem}</style>",
    "<h1>Unexpected request</h1><p>This address only accepts the sign-in redirect.</p>"
);

#[cfg(test)]
mod tests {
    use super::*;

    fn quick() -> LoopbackConfig {
        LoopbackConfig {
            timeout: Duration::from_secs(5),
            read_timeout: Duration::from_millis(500),
            max_bad_requests: 3,
        }
    }

    async fn raw(port: u16, request: &str) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
        s.write_all(request.as_bytes()).await.unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out).await;
        out
    }

    fn get(port: u16, target: &str) -> String {
        format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: test\r\n\r\n")
    }

    struct Harness {
        port: u16,
        state: Arc<ExpectedState>,
        cancel: CancellationToken,
        task: tokio::task::JoinHandle<Result<CallbackParams, LoopbackError>>,
    }

    async fn start(cfg: LoopbackConfig) -> Harness {
        let l = LoopbackListener::bind(RedirectPort::Random).await.unwrap();
        let port = l.port();
        let state = Arc::new(ExpectedState::generate());
        let cancel = CancellationToken::new();
        let (st, c) = (state.clone(), cancel.clone());
        let task = tokio::spawn(async move { l.wait(&st, &cfg, c).await });
        Harness {
            port,
            state,
            cancel,
            task,
        }
    }

    #[tokio::test]
    async fn binds_ipv4_loopback_only_and_builds_redirect_uri() {
        let l = LoopbackListener::bind(RedirectPort::Random).await.unwrap();
        assert_eq!(l.local_addr().ip(), Ipv4Addr::LOCALHOST);
        assert_ne!(l.port(), 0);
        assert_eq!(l.redirect_uri(), format!("http://127.0.0.1:{}/callback", l.port()));
    }

    #[tokio::test]
    async fn localhost_redirects_accept_only_the_localhost_host() {
        let l = LoopbackListener::bind_named(RedirectPort::Random, LoopbackHost::Localhost)
            .await
            .unwrap();
        let port = l.port();
        assert_eq!(l.local_addr().ip(), Ipv4Addr::LOCALHOST, "still binds 127.0.0.1 only");
        assert_eq!(l.redirect_uri(), format!("http://localhost:{port}/callback"));
        let state = Arc::new(ExpectedState::generate());
        let st = state.clone();
        let task = tokio::spawn(async move { l.wait(&st, &quick(), CancellationToken::new()).await });
        let target = format!("/callback?code=c&state={}", state.value());
        let wrong = raw(port, &get(port, &target)).await;
        assert!(wrong.starts_with("HTTP/1.1 400"), "{wrong}");
        let ok = raw(
            port,
            &format!("GET {target} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"),
        )
        .await;
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        assert_eq!(task.await.unwrap().unwrap().code.expose(), "c");
    }

    #[tokio::test]
    async fn fixed_port_in_use_is_reported_not_silently_changed() {
        let first = LoopbackListener::bind(RedirectPort::Random).await.unwrap();
        let err = LoopbackListener::bind(RedirectPort::Fixed(first.port()))
            .await
            .err()
            .unwrap();
        assert_eq!(err, LoopbackError::PortInUse(first.port()));
    }

    #[tokio::test]
    async fn valid_callback_returns_code_and_static_hardened_page() {
        let h = start(quick()).await;
        let target = format!(
            "/callback?code=the-code&state={}&iss=https%3A%2F%2Fbsky.social",
            h.state.value()
        );
        let resp = raw(h.port, &get(h.port, &target)).await;
        let params = h.task.await.unwrap().unwrap();
        assert_eq!(params.code.expose(), "the-code");
        assert_eq!(params.iss.as_deref(), Some("https://bsky.social"));
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        let lower = resp.to_ascii_lowercase();
        assert!(lower.contains("cache-control: no-store"));
        assert!(lower.contains("content-security-policy: default-src 'none'"));
        assert!(lower.contains("referrer-policy: no-referrer"));
        assert!(!resp.contains("the-code"));
        assert!(!resp.contains(h.state.value()));
    }

    #[tokio::test]
    async fn wrong_host_is_rejected_dns_rebinding_defense() {
        let h = start(LoopbackConfig {
            max_bad_requests: 4,
            ..quick()
        })
        .await;
        let target = format!("/callback?code=c&state={}", h.state.value());
        for host in ["localhost", "evil.example", "127.0.0.1", "127.0.0.1:1"] {
            let req = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n");
            let resp = raw(h.port, &req).await;
            assert!(resp.starts_with("HTTP/1.1 400"), "{host}: {resp}");
        }
        // Four bad requests reached the cap of 4, so the listener closed.
        assert_eq!(h.task.await.unwrap().unwrap_err(), LoopbackError::TooManyBadRequests);
    }

    #[tokio::test]
    async fn wrong_state_is_rejected_then_correct_state_succeeds() {
        let h = start(quick()).await;
        let resp = raw(h.port, &get(h.port, "/callback?code=evil&state=forged")).await;
        assert!(resp.starts_with("HTTP/1.1 400"));
        assert!(!h.task.is_finished());
        let ok = format!("/callback?code=good&state={}", h.state.value());
        raw(h.port, &get(h.port, &ok)).await;
        assert_eq!(h.task.await.unwrap().unwrap().code.expose(), "good");
    }

    #[tokio::test]
    async fn missing_code_with_valid_state_is_a_bad_request() {
        let h = start(quick()).await;
        let resp = raw(h.port, &get(h.port, &format!("/callback?state={}", h.state.value()))).await;
        assert!(resp.starts_with("HTTP/1.1 400"));
        h.cancel.cancel();
        assert_eq!(h.task.await.unwrap().unwrap_err(), LoopbackError::Canceled);
    }

    #[tokio::test]
    async fn other_paths_and_methods_are_rejected() {
        let h = start(LoopbackConfig {
            max_bad_requests: 10,
            ..quick()
        })
        .await;
        let s = h.state.value().to_owned();
        assert!(raw(h.port, &get(h.port, "/favicon.ico"))
            .await
            .starts_with("HTTP/1.1 404"));
        assert!(raw(h.port, &get(h.port, &format!("/callbackx?code=c&state={s}")))
            .await
            .starts_with("HTTP/1.1 404"));
        let post = format!(
            "POST /callback?code=c&state={s} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            h.port
        );
        assert!(raw(h.port, &post).await.starts_with("HTTP/1.1 405"));
        assert!(raw(h.port, "garbage\r\n\r\n").await.starts_with("HTTP/1.1 400"));
        assert!(!h.task.is_finished());
        h.cancel.cancel();
        assert_eq!(h.task.await.unwrap().unwrap_err(), LoopbackError::Canceled);
    }

    #[tokio::test]
    async fn oversized_request_is_rejected() {
        let h = start(quick()).await;
        let big = format!(
            "GET /callback?pad={} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            "a".repeat(9000),
            h.port
        );
        let resp = raw(h.port, &big).await;
        assert!(resp.starts_with("HTTP/1.1 431"), "{resp}");
        h.cancel.cancel();
        let _ = h.task.await;
    }

    #[tokio::test]
    async fn slow_client_does_not_block_others() {
        let h = start(quick()).await;
        let _slow = TcpStream::connect((Ipv4Addr::LOCALHOST, h.port)).await.unwrap();
        let ok = format!("/callback?code=fast&state={}", h.state.value());
        raw(h.port, &get(h.port, &ok)).await;
        assert_eq!(h.task.await.unwrap().unwrap().code.expose(), "fast");
    }

    #[tokio::test]
    async fn parameters_are_not_reflected_in_error_pages() {
        let h = start(quick()).await;
        let resp = raw(
            h.port,
            &get(h.port, "/callback?code=x&state=%3Cscript%3Ealert(1)%3C%2Fscript%3E"),
        )
        .await;
        assert!(!resp.contains("script"));
        assert!(!resp.contains("alert"));
        h.cancel.cancel();
        let _ = h.task.await;
    }

    #[tokio::test]
    async fn provider_error_with_valid_state_is_denied() {
        let h = start(quick()).await;
        let t = format!(
            "/callback?error=access_denied&error_description=nope&state={}",
            h.state.value()
        );
        let resp = raw(h.port, &get(h.port, &t)).await;
        assert!(resp.starts_with("HTTP/1.1 200"));
        assert_eq!(
            h.task.await.unwrap().unwrap_err(),
            LoopbackError::Denied {
                error: "access_denied".into()
            }
        );
    }

    #[tokio::test]
    async fn provider_error_with_forged_state_is_ignored() {
        let h = start(quick()).await;
        raw(h.port, &get(h.port, "/callback?error=access_denied&state=forged")).await;
        assert!(!h.task.is_finished());
        h.cancel.cancel();
        assert_eq!(h.task.await.unwrap().unwrap_err(), LoopbackError::Canceled);
    }

    #[tokio::test]
    async fn replay_after_success_cannot_connect() {
        let h = start(quick()).await;
        let t = format!("/callback?code=once&state={}", h.state.value());
        raw(h.port, &get(h.port, &t)).await;
        h.task.await.unwrap().unwrap();
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, h.port)).await.is_err());
    }

    #[tokio::test]
    async fn times_out() {
        let h = start(LoopbackConfig {
            timeout: Duration::from_millis(100),
            ..quick()
        })
        .await;
        assert_eq!(h.task.await.unwrap().unwrap_err(), LoopbackError::Timeout);
    }

    #[tokio::test]
    async fn cancel_stops_waiting() {
        let h = start(quick()).await;
        h.cancel.cancel();
        assert_eq!(h.task.await.unwrap().unwrap_err(), LoopbackError::Canceled);
    }
}
