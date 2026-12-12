//! Generic OAuth 2.0 authorization-code flow for desktop apps (RFC 6749, RFC 7636 PKCE,
//! RFC 8252 loopback redirect). Used by Google (YouTube) and TikTok, and by LinkedIn later.
//!
//! The client ID and optional secret are the user's own (bring your own credentials). Tokens
//! are returned to the caller, which stores them only in the OS keychain.

use reqwest::Client;
use time::OffsetDateTime;
use url::Url;

use super::atproto::AuthError;
use super::browser::{check_authorization_url, Browser};
use super::http::read_json;
use super::loopback::{CancellationToken, LoopbackConfig, LoopbackHost, LoopbackListener, RedirectPort};
use super::pkce::{Pkce, METHOD};
use super::state::ExpectedState;
use crate::secrets::SecretString;

/// A provider's endpoints and the scopes this app asks for.
#[derive(Debug, Clone)]
pub struct Provider {
    pub name: &'static str,
    pub auth_url: Url,
    pub token_url: Url,
    pub revoke_url: Option<Url>,
    pub scopes: Vec<String>,
    /// Extra authorization parameters, such as Google's `access_type=offline`.
    pub extra_auth_params: Vec<(String, String)>,
    /// Permits `http://127.0.0.1` endpoints for tests. Never set in the app.
    pub allow_insecure: bool,
    /// Random port (RFC 8252) or a fixed port registered with the provider.
    pub redirect_port: RedirectPort,
    /// `127.0.0.1` or `localhost` in the redirect URI.
    pub redirect_host: LoopbackHost,
    /// Standard OAuth 2.0, or TikTok's variant of it.
    pub dialect: Dialect,
}

/// How a provider departs from standard OAuth 2.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Standard,
    /// TikTok: `client_key` instead of `client_id`, comma-separated scopes, a hex-encoded PKCE
    /// challenge, errors returned in a 200 body, and revocation that names the client.
    Tiktok,
}

impl Dialect {
    fn client_param(self) -> &'static str {
        match self {
            Dialect::Standard => "client_id",
            Dialect::Tiktok => "client_key",
        }
    }

    fn scope_separator(self) -> &'static str {
        match self {
            Dialect::Standard => " ",
            Dialect::Tiktok => ",",
        }
    }
}

/// The user's registered developer app.
#[derive(Debug, Clone)]
pub struct OAuthClient {
    pub id: String,
    pub secret: Option<SecretString>,
}

#[derive(Debug, Clone)]
pub struct TokenSet {
    pub access: SecretString,
    pub refresh: Option<SecretString>,
    pub expires_at: Option<OffsetDateTime>,
    pub scope: String,
}

/// An authorization request waiting for the browser round trip.
pub struct PendingAuthorization {
    pub url: Url,
    pub state: ExpectedState,
    pub redirect_uri: String,
    pkce: Pkce,
}

/// Build the authorization URL with a fresh state and PKCE verifier. Pure; no network.
pub fn authorization_request(provider: &Provider, client: &OAuthClient, redirect_uri: &str) -> PendingAuthorization {
    let state = ExpectedState::generate();
    let pkce = match provider.dialect {
        Dialect::Standard => Pkce::generate(),
        Dialect::Tiktok => Pkce::generate_hex(),
    };
    let mut url = provider.auth_url.clone();
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair(provider.dialect.client_param(), &client.id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("scope", &provider.scopes.join(provider.dialect.scope_separator()))
            .append_pair("state", state.value())
            .append_pair("code_challenge", pkce.challenge())
            .append_pair("code_challenge_method", METHOD);
        for (k, v) in &provider.extra_auth_params {
            q.append_pair(k, v);
        }
    }
    PendingAuthorization {
        url,
        state,
        redirect_uri: redirect_uri.to_owned(),
        pkce,
    }
}

fn host_of(url: &Url) -> String {
    url.host_str().unwrap_or("the sign-in server").to_owned()
}

/// POST a form to the token endpoint and parse the token response.
async fn token_request(
    http: &Client,
    provider: &Provider,
    client: &OAuthClient,
    mut form: Vec<(&str, &str)>,
) -> Result<TokenSet, AuthError> {
    form.push((provider.dialect.client_param(), &client.id));
    if let Some(secret) = &client.secret {
        form.push(("client_secret", secret.expose()));
    }
    let resp = http
        .post(provider.token_url.clone())
        .header("accept", "application/json")
        .form(&form)
        .send()
        .await
        .map_err(|_| AuthError::Network(host_of(&provider.token_url)))?;
    let status = resp.status();
    let body = read_json(resp).await?;
    // TikTok reports token errors in a 200 body; nobody returns an `error` with a token.
    let error = body.get("error").and_then(|e| e.as_str()).filter(|e| !e.is_empty());
    if !status.is_success() || error.is_some() {
        let code = error.unwrap_or_default();
        return Err(match code {
            "invalid_grant" => AuthError::InvalidGrant,
            "invalid_client" | "unauthorized_client" => AuthError::Invalid(format!(
                "{} rejected the client ID or secret. Check them in Settings.",
                provider.name
            )),
            _ => AuthError::Protocol(format!("token endpoint returned {status} {code}")),
        });
    }
    let text = |k: &str| body.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let access = text("access_token").ok_or_else(|| AuthError::Protocol("no access_token in the response".into()))?;
    let expires_at = body
        .get("expires_in")
        .and_then(serde_json::Value::as_i64)
        .map(|secs| OffsetDateTime::now_utc() + time::Duration::seconds(secs));
    Ok(TokenSet {
        access: SecretString::new(access),
        refresh: text("refresh_token").map(SecretString::new),
        expires_at,
        scope: text("scope").unwrap_or_default().to_owned(),
    })
}

/// Exchange the authorization code for tokens.
pub async fn exchange_code(
    http: &Client,
    provider: &Provider,
    client: &OAuthClient,
    pending: &PendingAuthorization,
    code: &SecretString,
) -> Result<TokenSet, AuthError> {
    let form = vec![
        ("grant_type", "authorization_code"),
        ("code", code.expose()),
        ("redirect_uri", pending.redirect_uri.as_str()),
        ("code_verifier", pending.pkce.verifier().expose()),
    ];
    token_request(http, provider, client, form).await
}

/// Use a refresh token. The response may omit a new refresh token; the caller keeps the old one.
pub async fn refresh(
    http: &Client,
    provider: &Provider,
    client: &OAuthClient,
    refresh_token: &SecretString,
) -> Result<TokenSet, AuthError> {
    let form = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token.expose()),
    ];
    token_request(http, provider, client, form).await
}

/// Revoke a token at the provider, where supported.
pub async fn revoke(http: &Client, provider: &Provider, token: &SecretString) -> Result<(), AuthError> {
    let Some(url) = &provider.revoke_url else { return Ok(()) };
    let resp = http
        .post(url.clone())
        .form(&[("token", token.expose())])
        .send()
        .await
        .map_err(|_| AuthError::Network(host_of(url)))?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(AuthError::Protocol(format!("revocation returned {}", resp.status())))
    }
}

/// Revoke a token where the provider wants the client named too (TikTok).
pub async fn revoke_with_client(
    http: &Client,
    provider: &Provider,
    client: &OAuthClient,
    token: &SecretString,
) -> Result<(), AuthError> {
    let Some(url) = &provider.revoke_url else { return Ok(()) };
    let mut form = vec![
        (provider.dialect.client_param(), client.id.as_str()),
        ("token", token.expose()),
    ];
    if let Some(secret) = &client.secret {
        form.push(("client_secret", secret.expose()));
    }
    let resp = http
        .post(url.clone())
        .form(&form)
        .send()
        .await
        .map_err(|_| AuthError::Network(host_of(url)))?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(AuthError::Protocol(format!("revocation returned {}", resp.status())))
    }
}

/// Full interactive sign-in: loopback listener on the provider's port (random or fixed),
/// system browser, code exchange.
pub async fn authorize(
    http: &Client,
    provider: &Provider,
    client: &OAuthClient,
    browser: &dyn Browser,
    loopback: &LoopbackConfig,
    cancel: CancellationToken,
) -> Result<TokenSet, AuthError> {
    let listener = LoopbackListener::bind_named(provider.redirect_port, provider.redirect_host).await?;
    let pending = authorization_request(provider, client, &listener.redirect_uri());
    let url = check_authorization_url(pending.url.as_str(), provider.allow_insecure)
        .map_err(|e| AuthError::Invalid(e.to_string()))?;
    browser
        .open(&url)
        .map_err(|e| AuthError::Invalid(format!("Could not open your web browser ({e}).")))?;
    let callback = listener.wait(&pending.state, loopback, cancel).await?;
    exchange_code(http, provider, client, &pending, &callback.code).await
}

#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;

    /// A provider whose endpoints live on a local mock server.
    pub fn provider(base: &str) -> Provider {
        #[allow(clippy::unwrap_used)]
        let u = |p: &str| Url::parse(&format!("{base}{p}")).unwrap();
        Provider {
            name: "Test",
            auth_url: u("/o/oauth2/auth"),
            token_url: u("/token"),
            revoke_url: Some(u("/revoke")),
            scopes: vec!["scope.a".into(), "scope.b".into()],
            extra_auth_params: vec![("access_type".into(), "offline".into())],
            allow_insecure: true,
            redirect_port: RedirectPort::Random,
            redirect_host: LoopbackHost::Ip,
            dialect: Dialect::Standard,
        }
    }

    pub fn client() -> OAuthClient {
        OAuthClient {
            id: "client-123.apps".into(),
            secret: Some(SecretString::new("shh-client-secret".to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{client, provider};
    use super::*;
    use crate::oauth::browser::testing::CallbackBrowser;
    use crate::oauth::http::client as http_client;
    use serde_json::json;
    use std::collections::HashMap;
    use std::time::Duration;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn query(url: &Url) -> HashMap<String, String> {
        url.query_pairs().into_owned().collect()
    }

    #[test]
    fn authorization_url_carries_pkce_state_scopes_and_no_secret() {
        let p = provider("https://auth.example");
        let pending = authorization_request(&p, &client(), "http://127.0.0.1:5555/callback");
        let q = query(&pending.url);
        assert_eq!(pending.url.path(), "/o/oauth2/auth");
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["client_id"], "client-123.apps");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:5555/callback");
        assert_eq!(q["scope"], "scope.a scope.b");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["code_challenge"], pending.pkce.challenge());
        assert_eq!(q["state"], pending.state.value());
        assert_eq!(q["access_type"], "offline");
        assert!(!pending.url.as_str().contains("shh-client-secret"));
        let other = authorization_request(&p, &client(), "http://127.0.0.1:5555/callback");
        assert_ne!(query(&other.url)["state"], q["state"], "fresh state per attempt");
    }

    #[tokio::test]
    async fn exchange_sends_verifier_and_secret_and_parses_tokens() {
        let server = MockServer::start().await;
        let p = provider(&server.uri());
        let pending = authorization_request(&p, &client(), "http://127.0.0.1:5555/callback");
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("code=the-code"))
            .and(body_string_contains(format!(
                "code_verifier={}",
                pending.pkce.verifier().expose()
            )))
            .and(body_string_contains("client_secret=shh-client-secret"))
            .and(body_string_contains(
                "redirect_uri=http%3A%2F%2F127.0.0.1%3A5555%2Fcallback",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "ya29.access", "refresh_token": "1//refresh",
                "expires_in": 3599, "scope": "scope.a scope.b", "token_type": "Bearer"
            })))
            .expect(1)
            .mount(&server)
            .await;
        let before = OffsetDateTime::now_utc();
        let t = exchange_code(&http_client(), &p, &client(), &pending, &SecretString::new("the-code"))
            .await
            .unwrap();
        assert_eq!(t.access.expose(), "ya29.access");
        assert_eq!(t.refresh.unwrap().expose(), "1//refresh");
        assert_eq!(t.scope, "scope.a scope.b");
        let exp = t.expires_at.unwrap();
        assert!(exp > before + time::Duration::seconds(3500) && exp < before + time::Duration::seconds(3700));
    }

    #[tokio::test]
    async fn token_errors_map_to_actionable_auth_errors() {
        let server = MockServer::start().await;
        let p = provider(&server.uri());
        Mock::given(path("/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})))
            .mount(&server)
            .await;
        let r = refresh(&http_client(), &p, &client(), &SecretString::new("old")).await;
        assert!(matches!(r, Err(AuthError::InvalidGrant)), "{r:?}");

        let server = MockServer::start().await;
        let p = provider(&server.uri());
        Mock::given(path("/token"))
            .respond_with(ResponseTemplate::new(401).set_body_json(json!({"error": "invalid_client"})))
            .mount(&server)
            .await;
        let r = refresh(&http_client(), &p, &client(), &SecretString::new("old")).await;
        match r {
            Err(AuthError::Invalid(m)) => assert!(m.contains("Settings"), "{m}"),
            other => panic!("{other:?}"),
        }

        let server = MockServer::start().await;
        let p = provider(&server.uri());
        Mock::given(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token_type": "Bearer"})))
            .mount(&server)
            .await;
        let r = refresh(&http_client(), &p, &client(), &SecretString::new("old")).await;
        assert!(matches!(r, Err(AuthError::Protocol(_))), "{r:?}");
    }

    #[tokio::test]
    async fn authorize_uses_the_providers_fixed_port_and_localhost() {
        let server = MockServer::start().await;
        let port = {
            let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            probe.local_addr().unwrap().port()
        };
        let p = Provider {
            redirect_port: RedirectPort::Fixed(port),
            redirect_host: LoopbackHost::Localhost,
            ..provider(&server.uri())
        };
        Mock::given(path("/token"))
            .and(body_string_contains("redirect_uri=http%3A%2F%2Flocalhost%3A"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token": "acc"})))
            .expect(1)
            .mount(&server)
            .await;
        let browser = CallbackBrowser::new("c");
        let cfg = LoopbackConfig {
            timeout: Duration::from_secs(10),
            ..LoopbackConfig::default()
        };
        authorize(&http_client(), &p, &client(), &browser, &cfg, CancellationToken::new())
            .await
            .unwrap();
        let opened = browser.opened.lock().unwrap();
        assert_eq!(
            query(&opened[0])["redirect_uri"],
            format!("http://localhost:{port}/callback")
        );
    }

    #[tokio::test]
    async fn refresh_without_a_new_refresh_token_returns_none() {
        let server = MockServer::start().await;
        let p = provider(&server.uri());
        Mock::given(path("/token"))
            .and(body_string_contains("refresh_token=old"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"access_token": "new-access", "expires_in": 60})),
            )
            .mount(&server)
            .await;
        let t = refresh(&http_client(), &p, &client(), &SecretString::new("old"))
            .await
            .unwrap();
        assert_eq!(t.access.expose(), "new-access");
        assert!(t.refresh.is_none());
    }

    #[tokio::test]
    async fn revoke_posts_the_token_and_reports_failure() {
        let server = MockServer::start().await;
        let p = provider(&server.uri());
        Mock::given(path("/revoke"))
            .and(body_string_contains("token=tok"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        revoke(&http_client(), &p, &SecretString::new("tok")).await.unwrap();

        let server = MockServer::start().await;
        let p = provider(&server.uri());
        Mock::given(path("/revoke"))
            .respond_with(ResponseTemplate::new(400))
            .mount(&server)
            .await;
        assert!(revoke(&http_client(), &p, &SecretString::new("tok")).await.is_err());
        let none = Provider {
            revoke_url: None,
            ..provider(&server.uri())
        };
        revoke(&http_client(), &none, &SecretString::new("tok")).await.unwrap();
    }

    #[test]
    fn tokens_never_show_in_debug_output() {
        let t = TokenSet {
            access: SecretString::new("canary-access"),
            refresh: Some(SecretString::new("canary-refresh")),
            expires_at: None,
            scope: String::new(),
        };
        let dbg = format!("{t:?} {:?}", client());
        assert!(!dbg.contains("canary") && !dbg.contains("shh-client-secret"), "{dbg}");
    }

    #[tokio::test]
    async fn authorize_round_trips_through_the_browser_and_loopback() {
        let server = MockServer::start().await;
        let p = provider(&server.uri());
        Mock::given(path("/token"))
            .and(body_string_contains("code=browser-code"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "acc", "refresh_token": "ref", "expires_in": 3600, "scope": "scope.a"
            })))
            .expect(1)
            .mount(&server)
            .await;
        let browser = CallbackBrowser::new("browser-code");
        let cfg = LoopbackConfig {
            timeout: Duration::from_secs(10),
            ..LoopbackConfig::default()
        };
        let t = authorize(&http_client(), &p, &client(), &browser, &cfg, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(t.access.expose(), "acc");
        let opened = browser.opened.lock().unwrap();
        assert_eq!(opened.len(), 1);
        assert!(query(&opened[0])["redirect_uri"].starts_with("http://127.0.0.1:"));
    }

    #[tokio::test]
    async fn authorize_refuses_a_non_https_authorization_endpoint() {
        let p = Provider {
            allow_insecure: false,
            ..provider("http://auth.example")
        };
        let browser = CallbackBrowser::new("browser-code");
        let r = authorize(
            &http_client(),
            &p,
            &client(),
            &browser,
            &LoopbackConfig::default(),
            CancellationToken::new(),
        )
        .await;
        assert!(matches!(r, Err(AuthError::Invalid(_))), "{r:?}");
        assert!(browser.opened.lock().unwrap().is_empty());
    }

    fn tiktok(base: &str) -> Provider {
        Provider {
            dialect: Dialect::Tiktok,
            ..provider(base)
        }
    }

    #[test]
    fn tiktok_authorization_url_uses_client_key_comma_scopes_and_hex_pkce() {
        let pending = authorization_request(
            &tiktok("https://auth.example"),
            &client(),
            "http://127.0.0.1:5555/callback",
        );
        let q = query(&pending.url);
        assert_eq!(q["client_key"], "client-123.apps");
        assert!(!q.contains_key("client_id"));
        assert_eq!(q["scope"], "scope.a,scope.b");
        assert_eq!(
            q["code_challenge"],
            crate::oauth::pkce::s256_challenge_hex(pending.pkce.verifier().expose())
        );
        assert_eq!(q["code_challenge"].len(), 64);
        assert_eq!(q["code_challenge_method"], "S256");
    }

    #[tokio::test]
    async fn tiktok_token_requests_send_the_client_key_and_errors_in_a_200_body_count() {
        let server = MockServer::start().await;
        let p = tiktok(&server.uri());
        Mock::given(path("/token"))
            .and(body_string_contains("client_key=client-123.apps"))
            .and(body_string_contains("client_secret=shh-client-secret"))
            .and(body_string_contains("code_verifier="))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "act.1", "refresh_token": "rft.1", "expires_in": 86400,
                "open_id": "o-1", "scope": "user.info.basic,video.upload", "token_type": "Bearer"
            })))
            .expect(1)
            .mount(&server)
            .await;
        let pending = authorization_request(&p, &client(), "http://127.0.0.1:5555/callback");
        let t = exchange_code(&http_client(), &p, &client(), &pending, &SecretString::new("c"))
            .await
            .unwrap();
        assert_eq!(t.access.expose(), "act.1");
        assert_eq!(t.refresh.unwrap().expose(), "rft.1");
        assert_eq!(t.scope, "user.info.basic,video.upload");
        let sent = String::from_utf8(server.received_requests().await.unwrap()[0].body.clone()).unwrap();
        assert!(!sent.contains("client_id="), "{sent}");

        server.reset().await;
        Mock::given(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "error": "invalid_grant", "error_description": "Refresh token is invalid or expired."
            })))
            .mount(&server)
            .await;
        let e = refresh(&http_client(), &p, &client(), &SecretString::new("old"))
            .await
            .unwrap_err();
        assert!(matches!(e, AuthError::InvalidGrant), "{e:?}");
    }

    #[tokio::test]
    async fn tiktok_revocation_sends_the_client_key_and_secret() {
        let server = MockServer::start().await;
        let p = tiktok(&server.uri());
        Mock::given(path("/revoke"))
            .and(body_string_contains("client_key=client-123.apps"))
            .and(body_string_contains("client_secret=shh-client-secret"))
            .and(body_string_contains("token=act.1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .expect(1)
            .mount(&server)
            .await;
        revoke_with_client(&http_client(), &p, &client(), &SecretString::new("act.1"))
            .await
            .unwrap();
    }
}
