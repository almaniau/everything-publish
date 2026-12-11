//! Meta: Facebook Pages and Instagram (Business/Creator) Reels through the Graph API, with the
//! user's own Meta app (Facebook Login for Business, Development mode).
//!
//! - `auth`: one sign-in (fixed `localhost` loopback port, PKCE), long-lived user token, Page
//!   tokens, linked Instagram accounts; disconnect revokes the app's permissions.
//! - `instagram`: Reels through a resumable container (upload to `rupload.facebook.com`, no
//!   public URL), processing poll, `media_publish`.
//! - `facebook`: Page Reels (`video_reels`) for vertical clips up to 90 seconds, Page video
//!   (`videos`) for the rest, both uploaded to `rupload.facebook.com`.

pub mod auth;
pub mod facebook;
pub mod instagram;

use reqwest::StatusCode;
use serde_json::Value;
use url::Url;

use super::PublishError;
use crate::oauth::loopback::{LoopbackHost, RedirectPort};
use crate::oauth::oauth2::Provider;
use crate::secrets::SecretString;

/// Graph API version. v24.0 expired on 2026-10-06; v26.0 shipped 2026-07-29.
pub const GRAPH_VERSION: &str = "v26.0";

/// Default fixed loopback port. The redirect URI must be registered exactly in the Meta app.
pub const DEFAULT_REDIRECT_PORT: u16 = 53682;

/// Least privilege for posting to Pages the user manages and to their linked Instagram.
pub const SCOPES: [&str; 5] = [
    "pages_show_list",
    "pages_read_engagement",
    "pages_manage_posts",
    "instagram_basic",
    "instagram_content_publish",
];

#[derive(Debug, Clone)]
pub struct Endpoints {
    /// Login dialog, e.g. `https://www.facebook.com/v26.0/dialog/oauth`.
    pub auth: Url,
    /// Graph API base with a trailing slash, e.g. `https://graph.facebook.com/v26.0/`.
    pub graph: Url,
    /// Upload host base with a trailing slash, `https://rupload.facebook.com/`.
    pub rupload: Url,
    /// Permits `http://127.0.0.1` for tests against a mock server. Never set in the app.
    pub allow_insecure: bool,
}

#[allow(clippy::expect_used)]
fn url(s: &str) -> Url {
    Url::parse(s).expect("valid built-in URL")
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            auth: url(&format!("https://www.facebook.com/{GRAPH_VERSION}/dialog/oauth")),
            graph: url(&format!("https://graph.facebook.com/{GRAPH_VERSION}/")),
            rupload: url("https://rupload.facebook.com/"),
            allow_insecure: false,
        }
    }
}

impl Endpoints {
    /// All endpoints on one mock server (tests).
    pub fn local(base: &str) -> Self {
        Self {
            auth: url(&format!("{base}/dialog/oauth")),
            graph: url(&format!("{base}/graph/")),
            rupload: url(&format!("{base}/rupload/")),
            allow_insecure: true,
        }
    }

    /// A Graph API URL for a relative path such as `me/accounts`.
    pub fn graph_url(&self, path: &str) -> Result<Url, PublishError> {
        self.graph
            .join(path)
            .map_err(|_| PublishError::Validation(format!("bad Graph API path {path}")))
    }

    pub fn provider(&self, port: u16) -> Provider {
        Provider {
            name: "Meta",
            auth_url: self.auth.clone(),
            token_url: self
                .graph
                .join("oauth/access_token")
                .unwrap_or_else(|_| self.graph.clone()),
            revoke_url: None,
            scopes: SCOPES.iter().map(|s| (*s).to_owned()).collect(),
            extra_auth_params: Vec::new(),
            allow_insecure: self.allow_insecure,
            redirect_port: RedirectPort::Fixed(port),
            redirect_host: LoopbackHost::Localhost,
        }
    }
}

/// Persists a publish checkpoint (as JSON) and reports progress. Implemented by the runner.
pub trait Progress: Send {
    fn checkpoint(&mut self, phase: super::Phase, cp: &Value) -> Result<(), PublishError>;
    fn progress(&mut self, pct: u8);
}

fn unreachable(host: &str) -> PublishError {
    PublishError::Transient(format!("could not reach {host}"))
}

async fn graph_send(req: reqwest::RequestBuilder) -> Result<Value, PublishError> {
    let resp = req.send().await.map_err(|_| unreachable("graph.facebook.com"))?;
    let status = resp.status();
    let body = resp.json::<Value>().await.unwrap_or(Value::Null);
    if status.is_success() {
        Ok(body)
    } else {
        Err(graph_error(status, &body))
    }
}

/// `GET` a Graph API path with the Page token.
pub(crate) async fn graph_get(
    http: &reqwest::Client,
    endpoints: &Endpoints,
    path: &str,
    query: &[(&str, &str)],
    token: &SecretString,
) -> Result<Value, PublishError> {
    let mut url = endpoints.graph_url(path)?;
    url.query_pairs_mut().extend_pairs(query);
    graph_send(http.get(url).bearer_auth(token.expose())).await
}

/// `POST` a form to a Graph API path with the Page token.
pub(crate) async fn graph_post(
    http: &reqwest::Client,
    endpoints: &Endpoints,
    path: &str,
    form: &[(&str, &str)],
    token: &SecretString,
) -> Result<Value, PublishError> {
    let url = endpoints.graph_url(path)?;
    graph_send(http.post(url).bearer_auth(token.expose()).form(form)).await
}

/// Send the whole file to Meta's upload host (`rupload.facebook.com`), streamed from disk.
/// `upload_path` is relative to the upload host, so the file can only go to Meta.
pub(crate) async fn rupload(
    http: &reqwest::Client,
    endpoints: &Endpoints,
    upload_path: &str,
    token: &SecretString,
    file: &std::path::Path,
) -> Result<(), PublishError> {
    let url = endpoints
        .rupload
        .join(upload_path)
        .map_err(|_| PublishError::Validation("bad upload address".into()))?;
    let read = |e: std::io::Error| PublishError::Validation(format!("Cannot read the video file: {e}."));
    let size = tokio::fs::metadata(file).await.map_err(read)?.len();
    let handle = tokio::fs::File::open(file).await.map_err(read)?;
    let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(handle));
    let resp = http
        .post(url)
        .header("authorization", format!("OAuth {}", token.expose()))
        .header("offset", "0")
        .header("file_size", size.to_string())
        .header(reqwest::header::CONTENT_LENGTH, size.to_string())
        .body(body)
        .send()
        .await
        .map_err(|_| unreachable("rupload.facebook.com"))?;
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    let body = resp.json::<Value>().await.unwrap_or(Value::Null);
    let message: String = body
        .pointer("/debug_info/message")
        .or_else(|| body.pointer("/error/message"))
        .and_then(Value::as_str)
        .unwrap_or("no details")
        .chars()
        .take(200)
        .collect();
    Err(match status {
        StatusCode::UNAUTHORIZED => PublishError::NeedsReauth,
        StatusCode::TOO_MANY_REQUESTS => PublishError::RateLimited { retry_after_secs: None },
        s if s.is_server_error() => PublishError::Transient(format!("Meta's upload server answered {s}")),
        _ => PublishError::Validation(format!("Meta rejected the upload: {message}")),
    })
}

/// Save a typed checkpoint through the JSON-based [`Progress`].
pub(crate) fn save<T: serde::Serialize>(
    sink: &mut dyn Progress,
    phase: super::Phase,
    cp: &T,
) -> Result<(), PublishError> {
    let value = serde_json::to_value(cp).map_err(|e| PublishError::Transient(e.to_string()))?;
    sink.checkpoint(phase, &value)
}

/// The redirect URI to register in the Meta app for `port`.
pub fn redirect_uri(port: u16) -> String {
    format!("http://localhost:{port}/callback")
}

/// Map a Graph API error response to a retry decision. Messages are Meta's own, truncated.
pub fn graph_error(status: StatusCode, body: &Value) -> PublishError {
    let err = body.get("error");
    let int = |k: &str| err.and_then(|e| e.get(k)).and_then(Value::as_i64);
    let message: String = err
        .and_then(|e| e.get("error_user_msg").or_else(|| e.get("message")))
        .and_then(Value::as_str)
        .unwrap_or("no details")
        .chars()
        .take(200)
        .collect();
    match (int("code"), int("error_subcode")) {
        (Some(190 | 102), _) => PublishError::NeedsReauth,
        (Some(9), Some(2_207_042)) | (_, Some(2_207_042)) => PublishError::QuotaExhausted(
            "Instagram's limit of API posts in 24 hours is used up. Retry once the oldest of those posts is a day old."
                .into(),
        ),
        (Some(4 | 17 | 32 | 613), _) => PublishError::RateLimited { retry_after_secs: None },
        _ if status == StatusCode::UNAUTHORIZED => PublishError::NeedsReauth,
        _ if status.is_server_error() => PublishError::Transient(format!("Meta answered {status}: {message}")),
        (Some(_), _) => PublishError::Validation(format!("Meta rejected the post: {message}")),
        (None, _) if status.is_client_error() => {
            PublishError::Validation(format!("Meta rejected the post ({status})."))
        }
        (None, _) => PublishError::Transient(format!("Meta answered {status}.")),
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use crate::media::probe::{MediaInfo, VideoStream};

    pub fn media(w: u32, h: u32, rotation: u32, ms: u64) -> MediaInfo {
        MediaInfo {
            size_bytes: 256,
            duration_ms: Some(ms),
            container: "mp4".into(),
            video: Some(VideoStream {
                codec: "h264".into(),
                width: w,
                height: h,
                rotation,
                fps: Some(30.0),
            }),
            audio: None,
        }
    }

    /// Records checkpoints and progress.
    #[derive(Default)]
    pub struct Sink {
        pub saved: Vec<(super::super::Phase, Value)>,
        pub pct: Vec<u8>,
    }

    impl Progress for Sink {
        fn checkpoint(&mut self, phase: super::super::Phase, cp: &Value) -> Result<(), PublishError> {
            self.saved.push((phase, cp.clone()));
            Ok(())
        }
        fn progress(&mut self, pct: u8) {
            self.pct.push(pct);
        }
    }

    /// A 256-byte stand-in video file.
    pub fn clip() -> (tempfile::TempDir, std::path::PathBuf) {
        #[allow(clippy::unwrap_used)]
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("clip.mp4");
        #[allow(clippy::unwrap_used)]
        std::fs::write(&file, vec![7u8; 256]).unwrap();
        (dir, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn provider_uses_the_fixed_localhost_redirect_and_page_scopes() {
        let p = Endpoints::default().provider(DEFAULT_REDIRECT_PORT);
        assert_eq!(p.redirect_port, RedirectPort::Fixed(53682));
        assert_eq!(p.redirect_host, LoopbackHost::Localhost);
        assert_eq!(p.auth_url.host_str(), Some("www.facebook.com"));
        assert!(p.auth_url.path().contains(GRAPH_VERSION));
        assert_eq!(
            p.token_url.as_str(),
            "https://graph.facebook.com/v26.0/oauth/access_token"
        );
        assert!(p.scopes.contains(&"instagram_content_publish".to_owned()));
        assert!(p.scopes.contains(&"pages_manage_posts".to_owned()));
        assert!(!p.scopes.iter().any(|s| s == "business_management"));
        assert!(!p.allow_insecure);
        assert_eq!(redirect_uri(53682), "http://localhost:53682/callback");
    }

    fn err(code: i64, subcode: Option<i64>, message: &str) -> Value {
        json!({"error": {"message": message, "type": "OAuthException", "code": code, "error_subcode": subcode}})
    }

    #[test]
    fn graph_errors_map_to_retry_decisions() {
        let bad = StatusCode::BAD_REQUEST;
        assert_eq!(graph_error(bad, &err(190, None, "expired")), PublishError::NeedsReauth);
        assert_eq!(graph_error(bad, &err(102, None, "session")), PublishError::NeedsReauth);
        for code in [4, 17, 32, 613] {
            assert!(
                matches!(
                    graph_error(bad, &err(code, None, "slow down")),
                    PublishError::RateLimited { .. }
                ),
                "{code}"
            );
        }
        match graph_error(bad, &err(9, Some(2_207_042), "limit")) {
            PublishError::QuotaExhausted(m) => assert!(m.contains("24 hours"), "{m}"),
            other => panic!("{other:?}"),
        }
        match graph_error(bad, &err(100, None, &"Bad caption ".repeat(50))) {
            PublishError::Validation(m) => {
                assert!(m.starts_with("Meta rejected the post: Bad caption"), "{m}");
                assert!(m.chars().count() <= 230, "{m}");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            graph_error(StatusCode::BAD_GATEWAY, &json!({})),
            PublishError::Transient(_)
        ));
        assert!(matches!(
            graph_error(StatusCode::INTERNAL_SERVER_ERROR, &err(2, None, "unexpected")),
            PublishError::Transient(_)
        ));
        assert_eq!(
            graph_error(StatusCode::UNAUTHORIZED, &json!({})),
            PublishError::NeedsReauth
        );
    }
}
