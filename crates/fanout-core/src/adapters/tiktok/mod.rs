//! TikTok, through Login Kit for Desktop and the Content Posting API's Upload (inbox draft)
//! flow. Without TikTok's audit, Direct Post is private-only and needs a private account, so
//! Fanout sends drafts: the user finishes and posts each one in the TikTok app.
//!
//! - `auth`: sign-in (hex PKCE, random loopback port), user lookup, token refresh, revoke.
//! - `metadata`: length, size, and caption checks.
//! - `upload`: chunked inbox upload with a saved `publish_id`, then status polling.

pub mod auth;
pub mod metadata;
pub mod upload;

use url::Url;

use crate::oauth::loopback::{LoopbackHost, RedirectPort};
use crate::oauth::oauth2::{Dialect, Provider};

/// Read the user's display name; upload videos to their inbox as drafts.
pub const SCOPES: [&str; 2] = ["user.info.basic", "video.upload"];

#[derive(Debug, Clone)]
pub struct Endpoints {
    pub auth: Url,
    pub token: Url,
    pub revoke: Url,
    /// Base for API calls, e.g. `https://open.tiktokapis.com/v2/`.
    pub api: Url,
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
            auth: url("https://www.tiktok.com/v2/auth/authorize/"),
            token: url("https://open.tiktokapis.com/v2/oauth/token/"),
            revoke: url("https://open.tiktokapis.com/v2/oauth/revoke/"),
            api: url("https://open.tiktokapis.com/v2/"),
            allow_insecure: false,
        }
    }
}

impl Endpoints {
    /// All endpoints on one mock server (tests).
    pub fn local(base: &str) -> Self {
        Self {
            auth: url(&format!("{base}/v2/auth/authorize/")),
            token: url(&format!("{base}/v2/oauth/token/")),
            revoke: url(&format!("{base}/v2/oauth/revoke/")),
            api: url(&format!("{base}/v2/")),
            allow_insecure: true,
        }
    }

    pub fn provider(&self) -> Provider {
        Provider {
            name: "TikTok",
            auth_url: self.auth.clone(),
            token_url: self.token.clone(),
            revoke_url: Some(self.revoke.clone()),
            scopes: SCOPES.iter().map(|s| (*s).to_owned()).collect(),
            extra_auth_params: Vec::new(),
            allow_insecure: self.allow_insecure,
            redirect_port: RedirectPort::Random,
            redirect_host: LoopbackHost::Ip,
            dialect: Dialect::Tiktok,
        }
    }

    /// An API URL under the base, e.g. `api("user/info/")`.
    pub fn api(&self, path: &str) -> Result<Url, url::ParseError> {
        self.api.join(path)
    }
}
