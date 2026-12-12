//! YouTube, including Shorts, through the YouTube Data API v3 with the user's own Google
//! Cloud OAuth client ("Desktop app" type).
//!
//! - `auth`: sign-in (OAuth2 + PKCE, random loopback port), channel lookup, token refresh.
//! - `metadata`: title/description/privacy validation and the Shorts check.
//! - `upload`: resumable upload with a persisted session URI, so a crash resumes mid-file.

pub mod auth;
pub mod metadata;
pub mod upload;

use url::Url;

use crate::oauth::loopback::{LoopbackHost, RedirectPort};
use crate::oauth::oauth2::{Dialect, Provider};

/// Upload a video, and read the signed-in user's channel (title and handle).
pub const SCOPES: [&str; 2] = [
    "https://www.googleapis.com/auth/youtube.upload",
    "https://www.googleapis.com/auth/youtube.readonly",
];

#[derive(Debug, Clone)]
pub struct Endpoints {
    pub auth: Url,
    pub token: Url,
    pub revoke: Url,
    /// Base for Data API calls, e.g. `https://www.googleapis.com/youtube/v3`.
    pub api: Url,
    /// Resumable upload endpoint for videos.
    pub upload: Url,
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
            auth: url("https://accounts.google.com/o/oauth2/v2/auth"),
            token: url("https://oauth2.googleapis.com/token"),
            revoke: url("https://oauth2.googleapis.com/revoke"),
            api: url("https://www.googleapis.com/youtube/v3"),
            upload: url("https://www.googleapis.com/upload/youtube/v3/videos"),
            allow_insecure: false,
        }
    }
}

impl Endpoints {
    /// All endpoints on one mock server (tests).
    pub fn local(base: &str) -> Self {
        Self {
            auth: url(&format!("{base}/o/oauth2/v2/auth")),
            token: url(&format!("{base}/token")),
            revoke: url(&format!("{base}/revoke")),
            api: url(&format!("{base}/youtube/v3")),
            upload: url(&format!("{base}/upload/youtube/v3/videos")),
            allow_insecure: true,
        }
    }

    pub fn provider(&self) -> Provider {
        Provider {
            name: "Google",
            auth_url: self.auth.clone(),
            token_url: self.token.clone(),
            revoke_url: Some(self.revoke.clone()),
            scopes: SCOPES.iter().map(|s| (*s).to_owned()).collect(),
            // Offline access returns a refresh token; consent makes Google send it again on
            // every reconnect.
            extra_auth_params: vec![
                ("access_type".into(), "offline".into()),
                ("prompt".into(), "consent".into()),
            ],
            allow_insecure: self.allow_insecure,
            redirect_port: RedirectPort::Random,
            redirect_host: LoopbackHost::Ip,
            dialect: Dialect::Standard,
        }
    }
}

/// Public link to a video. Shorts get the Shorts player link.
pub fn video_url(video_id: &str, short: bool) -> String {
    if short {
        format!("https://www.youtube.com/shorts/{video_id}")
    } else {
        format!("https://www.youtube.com/watch?v={video_id}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_provider_asks_for_offline_upload_access() {
        let p = Endpoints::default().provider();
        assert_eq!(p.auth_url.host_str(), Some("accounts.google.com"));
        assert!(!p.allow_insecure);
        assert!(p.scopes.iter().any(|s| s.ends_with("youtube.upload")));
        assert!(p.extra_auth_params.contains(&("access_type".into(), "offline".into())));
    }

    #[test]
    fn links_point_at_youtube() {
        assert_eq!(video_url("abc", true), "https://www.youtube.com/shorts/abc");
        assert_eq!(video_url("abc", false), "https://www.youtube.com/watch?v=abc");
    }
}
