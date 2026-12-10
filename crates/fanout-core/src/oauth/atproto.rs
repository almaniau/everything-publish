//! AT Protocol OAuth client (public "loopback" client, no client secret).
//!
//! Flow: handle -> DID -> DID document -> PDS -> protected-resource metadata -> authorization
//! server metadata (validated) -> PAR with PKCE + DPoP -> system browser -> loopback callback
//! (`iss` checked) -> token exchange (DPoP-bound, `sub` checked) -> refresh as needed.
//! Spec: <https://atproto.com/specs/oauth>.

use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use url::Url;

use super::dpop::{DpopKey, NonceStore};
use super::http::{check_endpoint, dpop_send, get_json, Body, HttpError};
use super::loopback::{CallbackParams, LoopbackError};
use super::pkce::Pkce;
use super::state::ExpectedState;
use crate::secrets::SecretString;

pub const DEFAULT_SCOPE: &str = "atproto transition:generic";

#[derive(Debug, Clone)]
pub struct AtprotoConfig {
    /// Service used for `com.atproto.identity.resolveHandle` (covers DNS and HTTPS handles).
    pub handle_resolver: Url,
    pub plc_directory: Url,
    pub scope: String,
    /// Tests only: admit `http://127.0.0.1` endpoints.
    pub allow_insecure: bool,
}

impl Default for AtprotoConfig {
    fn default() -> Self {
        #[allow(clippy::expect_used)]
        Self {
            handle_resolver: Url::parse("https://public.api.bsky.app").expect("static url"),
            plc_directory: Url::parse("https://plc.directory").expect("static url"),
            scope: DEFAULT_SCOPE.to_owned(),
            allow_insecure: false,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AuthError {
    #[error("{0}")]
    Invalid(String),
    #[error("could not reach {0}")]
    Network(String),
    #[error("the server responded unexpectedly: {0}")]
    Protocol(String),
    #[error("the sign-in has expired or was revoked. Reconnect the account.")]
    InvalidGrant,
    #[error(transparent)]
    Loopback(#[from] LoopbackError),
}

impl From<HttpError> for AuthError {
    fn from(e: HttpError) -> Self {
        match e {
            HttpError::Network(m) => AuthError::Network(m),
            HttpError::Protocol(m) => AuthError::Protocol(m),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub did: String,
    /// Verified handle (bidirectional), lowercase.
    pub handle: String,
    pub pds: Url,
}

/// Endpoints of a validated authorization server. Persisted (non-secret) with the account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthServer {
    pub issuer: String,
    pub authorization_endpoint: Url,
    pub token_endpoint: Url,
    pub par_endpoint: Url,
    pub revocation_endpoint: Option<Url>,
}

#[derive(Debug)]
pub struct Tokens {
    pub access: SecretString,
    pub refresh: Option<SecretString>,
    pub expires_at: OffsetDateTime,
    pub scope: String,
    pub sub: String,
}

/// Everything needed to finish a login after the browser round trip.
#[derive(Debug)]
pub struct PendingLogin {
    pub identity: Identity,
    pub server: AuthServer,
    pub pkce: Pkce,
    pub state: ExpectedState,
    pub dpop: DpopKey,
    pub client_id: String,
    pub redirect_uri: String,
    pub authorize_url: Url,
}

/// Normalize and validate a handle (`@Alice.bsky.social` -> `alice.bsky.social`).
pub fn normalize_handle(input: &str) -> Result<String, AuthError> {
    let handle = input.trim().trim_start_matches('@').to_ascii_lowercase();
    let invalid = || AuthError::Invalid(format!("\"{}\" is not a valid Bluesky handle.", input.trim()));
    if handle.is_empty() || handle.len() > 253 {
        return Err(invalid());
    }
    let labels: Vec<&str> = handle.split('.').collect();
    if labels.len() < 2 {
        return Err(invalid());
    }
    for label in &labels {
        let ok = (1..=63).contains(&label.len())
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-');
        if !ok {
            return Err(invalid());
        }
    }
    if labels
        .last()
        .is_some_and(|tld| tld.starts_with(|c: char| c.is_ascii_digit()))
    {
        return Err(invalid());
    }
    Ok(handle)
}

/// Loopback client id: `http://localhost?redirect_uri=..&scope=..` (no client metadata document).
pub fn client_id(redirect_uri: &str, scope: &str) -> String {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", scope)
        .finish();
    format!("http://localhost?{query}")
}

fn join(base: &Url, path: &str) -> String {
    format!(
        "{}/{}",
        base.as_str().trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

fn oauth_error(body: &Value) -> String {
    let error = body.get("error").and_then(Value::as_str).unwrap_or("unknown_error");
    match body.get("error_description").and_then(Value::as_str) {
        Some(d) => format!("{error}: {d}"),
        None => error.to_owned(),
    }
}

fn str_field<'a>(v: &'a Value, field: &str) -> Option<&'a str> {
    v.get(field).and_then(Value::as_str)
}

async fn resolve_handle(http: &Client, cfg: &AtprotoConfig, handle: &str) -> Result<Option<String>, AuthError> {
    let mut url = check_endpoint(
        &join(&cfg.handle_resolver, "xrpc/com.atproto.identity.resolveHandle"),
        cfg.allow_insecure,
    )?;
    url.query_pairs_mut().append_pair("handle", handle);
    let (status, body) = get_json(http, &url).await?;
    if status.is_server_error() {
        return Err(AuthError::Network(format!(
            "{} (server error {status})",
            url.host_str().unwrap_or("resolver")
        )));
    }
    Ok(match (status, str_field(&body, "did")) {
        (StatusCode::OK, Some(did)) if did.starts_with("did:") => Some(did.to_owned()),
        _ => None,
    })
}

fn did_document_url(cfg: &AtprotoConfig, did: &str) -> Result<String, AuthError> {
    if let Some(id) = did.strip_prefix("did:plc:") {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
            return Err(AuthError::Invalid(format!("\"{did}\" is not a valid DID.")));
        }
        return Ok(join(&cfg.plc_directory, did));
    }
    if let Some(host) = did.strip_prefix("did:web:") {
        let host = host.replace("%3A", ":").replace("%3a", ":");
        let valid = !host.is_empty()
            && host.matches(':').count() <= 1
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'));
        if !valid {
            return Err(AuthError::Invalid(format!(
                "\"{did}\" is not a supported did:web identifier."
            )));
        }
        let scheme = if cfg.allow_insecure && host.starts_with("127.0.0.1") {
            "http"
        } else {
            "https"
        };
        return Ok(format!("{scheme}://{host}/.well-known/did.json"));
    }
    Err(AuthError::Invalid(format!("\"{did}\" uses an unsupported DID method.")))
}

pub async fn resolve_identity(http: &Client, cfg: &AtprotoConfig, input: &str) -> Result<Identity, AuthError> {
    let trimmed = input.trim().trim_start_matches('@');
    let (did, claimed_handle) = if trimmed.starts_with("did:") {
        (trimmed.to_owned(), None)
    } else {
        let handle = normalize_handle(trimmed)?;
        let did = resolve_handle(http, cfg, &handle)
            .await?
            .ok_or_else(|| AuthError::Invalid(format!("Could not find the account @{handle}. Check the spelling.")))?;
        (did, Some(handle))
    };

    let doc_url = check_endpoint(&did_document_url(cfg, &did)?, cfg.allow_insecure)?;
    let (status, doc) = get_json(http, &doc_url).await?;
    if status != StatusCode::OK {
        return Err(AuthError::Protocol(format!(
            "could not load the identity record for {did} ({status})"
        )));
    }
    if str_field(&doc, "id") != Some(did.as_str()) {
        return Err(AuthError::Protocol("identity record does not match the account".into()));
    }
    let pds = doc
        .get("service")
        .and_then(Value::as_array)
        .and_then(|services| {
            services.iter().find(|s| {
                str_field(s, "id").is_some_and(|id| id == "#atproto_pds" || id == format!("{did}#atproto_pds"))
                    && str_field(s, "type") == Some("AtprotoPersonalDataServer")
            })
        })
        .and_then(|s| str_field(s, "serviceEndpoint"))
        .ok_or_else(|| AuthError::Protocol("identity record has no personal data server".into()))?;
    let pds = check_endpoint(pds, cfg.allow_insecure)?;
    let aliases: Vec<String> = doc
        .get("alsoKnownAs")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter_map(|s| s.strip_prefix("at://"))
                .map(str::to_ascii_lowercase)
                .collect()
        })
        .unwrap_or_default();

    let handle = match claimed_handle {
        Some(h) if aliases.contains(&h) => h,
        Some(h) => {
            return Err(AuthError::Invalid(format!(
                "The handle @{h} is not confirmed by its account. Sign in with the account's DID."
            )))
        }
        None => match aliases.first() {
            Some(h)
                if normalize_handle(h).is_ok()
                    && resolve_handle(http, cfg, h).await?.as_deref() == Some(did.as_str()) =>
            {
                h.clone()
            }
            _ => did.clone(),
        },
    };
    Ok(Identity { did, handle, pds })
}

pub async fn discover_auth_server(http: &Client, cfg: &AtprotoConfig, pds: &Url) -> Result<AuthServer, AuthError> {
    let prm_url = check_endpoint(&join(pds, ".well-known/oauth-protected-resource"), cfg.allow_insecure)?;
    let (status, prm) = get_json(http, &prm_url).await?;
    let issuer = prm
        .get("authorization_servers")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .filter(|_| status == StatusCode::OK)
        .ok_or_else(|| AuthError::Protocol("the server does not advertise an authorization server".into()))?;
    let issuer_url = check_endpoint(issuer, cfg.allow_insecure)?;
    let issuer = issuer.trim_end_matches('/').to_owned();

    let (status, meta) = get_json(
        http,
        &check_endpoint(
            &join(&issuer_url, ".well-known/oauth-authorization-server"),
            cfg.allow_insecure,
        )?,
    )
    .await?;
    let bad = |what: &str| AuthError::Protocol(format!("authorization server metadata: {what}"));
    if status != StatusCode::OK {
        return Err(bad("not available"));
    }
    if str_field(&meta, "issuer").map(|i| i.trim_end_matches('/')) != Some(issuer.as_str()) {
        return Err(bad("issuer mismatch"));
    }
    let contains = |field: &str, value: &str| {
        meta.get(field)
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(value)))
    };
    for (field, value) in [
        ("dpop_signing_alg_values_supported", "ES256"),
        ("scopes_supported", "atproto"),
        ("response_types_supported", "code"),
        ("code_challenge_methods_supported", "S256"),
        ("token_endpoint_auth_methods_supported", "none"),
    ] {
        if !contains(field, value) {
            return Err(bad(&format!("{field} lacks {value}")));
        }
    }
    if meta
        .get("authorization_response_iss_parameter_supported")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return Err(bad("iss parameter unsupported"));
    }
    let endpoint = |field: &str| -> Result<Url, AuthError> {
        let raw = str_field(&meta, field).ok_or_else(|| bad(&format!("missing {field}")))?;
        Ok(check_endpoint(raw, cfg.allow_insecure)?)
    };
    Ok(AuthServer {
        authorization_endpoint: endpoint("authorization_endpoint")?,
        token_endpoint: endpoint("token_endpoint")?,
        par_endpoint: endpoint("pushed_authorization_request_endpoint")?,
        revocation_endpoint: match str_field(&meta, "revocation_endpoint") {
            Some(raw) => Some(check_endpoint(raw, cfg.allow_insecure)?),
            None => None,
        },
        issuer,
    })
}

fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}

/// Resolve, discover, and push the authorization request. Open `authorize_url` next.
pub async fn start_login(
    http: &Client,
    cfg: &AtprotoConfig,
    nonces: &NonceStore,
    input: &str,
    redirect_uri: &str,
) -> Result<PendingLogin, AuthError> {
    let identity = resolve_identity(http, cfg, input).await?;
    let server = discover_auth_server(http, cfg, &identity.pds).await?;
    let (pkce, state, dpop) = (Pkce::generate(), ExpectedState::generate(), DpopKey::generate());
    let client_id = client_id(redirect_uri, &cfg.scope);
    let form = pairs(&[
        ("client_id", &client_id),
        ("response_type", "code"),
        ("code_challenge", pkce.challenge()),
        ("code_challenge_method", super::pkce::METHOD),
        ("state", state.value()),
        ("redirect_uri", redirect_uri),
        ("scope", &cfg.scope),
        ("login_hint", &identity.handle),
    ]);
    let (status, body) = dpop_send(
        http,
        &dpop,
        nonces,
        Method::POST,
        &server.par_endpoint,
        None,
        &Body::Form(form),
    )
    .await?;
    let request_uri = str_field(&body, "request_uri")
        .filter(|_| status.is_success())
        .ok_or_else(|| AuthError::Protocol(format!("sign-in request was refused ({})", oauth_error(&body))))?;
    let mut authorize_url = server.authorization_endpoint.clone();
    authorize_url
        .query_pairs_mut()
        .append_pair("client_id", &client_id)
        .append_pair("request_uri", request_uri);
    Ok(PendingLogin {
        identity,
        server,
        pkce,
        state,
        dpop,
        client_id,
        redirect_uri: redirect_uri.to_owned(),
        authorize_url,
    })
}

async fn token_request(
    http: &Client,
    nonces: &NonceStore,
    dpop: &DpopKey,
    endpoint: &Url,
    form: Vec<(String, String)>,
    expected_sub: &str,
) -> Result<Tokens, AuthError> {
    let (status, body) = dpop_send(http, dpop, nonces, Method::POST, endpoint, None, &Body::Form(form)).await?;
    if status.is_server_error() {
        return Err(AuthError::Network(format!(
            "{} (server error {status})",
            endpoint.host_str().unwrap_or("server")
        )));
    }
    if !status.is_success() {
        return Err(match str_field(&body, "error") {
            Some("invalid_grant") => AuthError::InvalidGrant,
            _ => AuthError::Protocol(format!("token request failed ({})", oauth_error(&body))),
        });
    }
    let bad = |what: &str| AuthError::Protocol(format!("token response: {what}"));
    if !str_field(&body, "token_type").is_some_and(|t| t.eq_ignore_ascii_case("DPoP")) {
        return Err(bad("not DPoP-bound"));
    }
    if str_field(&body, "sub") != Some(expected_sub) {
        return Err(bad("issued for a different account"));
    }
    let scope = str_field(&body, "scope").unwrap_or_default();
    if !scope.split_whitespace().any(|s| s == "atproto") {
        return Err(bad("missing atproto scope"));
    }
    let access = str_field(&body, "access_token")
        .filter(|t| !t.is_empty())
        .ok_or_else(|| bad("missing access token"))?;
    let expires_in = body
        .get("expires_in")
        .and_then(Value::as_i64)
        .unwrap_or(300)
        .clamp(0, 86_400);
    Ok(Tokens {
        access: SecretString::new(access),
        refresh: str_field(&body, "refresh_token").map(SecretString::new),
        expires_at: OffsetDateTime::now_utc() + time::Duration::seconds(expires_in),
        scope: scope.to_owned(),
        sub: expected_sub.to_owned(),
    })
}

/// Verify the callback's issuer, exchange the code, and check the token subject.
pub async fn finish_login(
    http: &Client,
    nonces: &NonceStore,
    pending: &PendingLogin,
    callback: CallbackParams,
) -> Result<Tokens, AuthError> {
    if callback.iss.as_deref().map(|i| i.trim_end_matches('/')) != Some(pending.server.issuer.as_str()) {
        return Err(AuthError::Protocol(
            "the sign-in response came from an unexpected server".into(),
        ));
    }
    let form = pairs(&[
        ("grant_type", "authorization_code"),
        ("code", callback.code.expose()),
        ("redirect_uri", &pending.redirect_uri),
        ("client_id", &pending.client_id),
        ("code_verifier", pending.pkce.verifier().expose()),
    ]);
    token_request(
        http,
        nonces,
        &pending.dpop,
        &pending.server.token_endpoint,
        form,
        &pending.identity.did,
    )
    .await
}

/// Exchange a refresh token. Refresh tokens rotate: store the new one.
pub async fn refresh(
    http: &Client,
    nonces: &NonceStore,
    server: &AuthServer,
    client_id: &str,
    dpop: &DpopKey,
    refresh_token: &SecretString,
    expected_sub: &str,
) -> Result<Tokens, AuthError> {
    let form = pairs(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token.expose()),
        ("client_id", client_id),
    ]);
    token_request(http, nonces, dpop, &server.token_endpoint, form, expected_sub).await
}

/// Best-effort token revocation (RFC 7009). Errors are reported but callers continue.
pub async fn revoke(
    http: &Client,
    nonces: &NonceStore,
    server: &AuthServer,
    client_id: &str,
    dpop: &DpopKey,
    token: &SecretString,
) -> Result<(), AuthError> {
    let Some(endpoint) = &server.revocation_endpoint else {
        return Ok(());
    };
    let form = pairs(&[("token", token.expose()), ("client_id", client_id)]);
    let (status, body) = dpop_send(http, dpop, nonces, Method::POST, endpoint, None, &Body::Form(form)).await?;
    if status.is_success() {
        Ok(())
    } else {
        Err(AuthError::Protocol(format!(
            "revocation failed ({})",
            oauth_error(&body)
        )))
    }
}

#[cfg(test)]
pub(crate) mod test_world {
    //! A fake AT Protocol network on one wiremock server: handle resolver, PLC directory,
    //! PDS, and authorization server.

    use serde_json::json;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    pub const DID: &str = "did:plc:alice123";
    pub const HANDLE: &str = "alice.test";

    pub struct World {
        pub server: MockServer,
        pub cfg: AtprotoConfig,
    }

    impl World {
        pub fn base(&self) -> String {
            self.server.uri()
        }

        pub fn as_metadata(&self) -> Value {
            let b = self.base();
            json!({
                "issuer": b,
                "authorization_endpoint": format!("{b}/oauth/authorize"),
                "token_endpoint": format!("{b}/oauth/token"),
                "pushed_authorization_request_endpoint": format!("{b}/oauth/par"),
                "revocation_endpoint": format!("{b}/oauth/revoke"),
                "require_pushed_authorization_requests": true,
                "dpop_signing_alg_values_supported": ["RS256", "ES256"],
                "scopes_supported": ["atproto", "transition:generic"],
                "response_types_supported": ["code"],
                "code_challenge_methods_supported": ["S256"],
                "token_endpoint_auth_methods_supported": ["none", "private_key_jwt"],
                "authorization_response_iss_parameter_supported": true
            })
        }

        pub fn did_doc(&self, also_known_as: &str) -> Value {
            json!({
                "id": DID,
                "alsoKnownAs": [format!("at://{also_known_as}")],
                "service": [{
                    "id": "#atproto_pds",
                    "type": "AtprotoPersonalDataServer",
                    "serviceEndpoint": self.base()
                }]
            })
        }

        pub async fn mount_identity(&self) {
            Mock::given(method("GET"))
                .and(path("/xrpc/com.atproto.identity.resolveHandle"))
                .and(query_param("handle", HANDLE))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "did": DID })))
                .mount(&self.server)
                .await;
            Mock::given(method("GET"))
                .and(path(format!("/{DID}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(self.did_doc(HANDLE)))
                .mount(&self.server)
                .await;
        }

        pub async fn mount_discovery(&self) {
            Mock::given(method("GET"))
                .and(path("/.well-known/oauth-protected-resource"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(json!({ "resource": self.base(), "authorization_servers": [self.base()] })),
                )
                .mount(&self.server)
                .await;
            Mock::given(method("GET"))
                .and(path("/.well-known/oauth-authorization-server"))
                .respond_with(ResponseTemplate::new(200).set_body_json(self.as_metadata()))
                .mount(&self.server)
                .await;
        }

        pub async fn mount_par(&self) {
            Mock::given(method("POST"))
                .and(path("/oauth/par"))
                .respond_with(ResponseTemplate::new(201).set_body_json(
                    json!({ "request_uri": "urn:ietf:params:oauth:request_uri:req-1", "expires_in": 299 }),
                ))
                .mount(&self.server)
                .await;
        }

        pub fn token_response(&self, sub: &str) -> Value {
            json!({
                "access_token": "at-1",
                "token_type": "DPoP",
                "expires_in": 1800,
                "refresh_token": "rt-1",
                "scope": "atproto transition:generic",
                "sub": sub
            })
        }
    }

    pub async fn world() -> World {
        let server = MockServer::start().await;
        let base = Url::parse(&server.uri()).unwrap();
        let cfg = AtprotoConfig {
            handle_resolver: base.clone(),
            plc_directory: base,
            scope: DEFAULT_SCOPE.into(),
            allow_insecure: true,
        };
        World { server, cfg }
    }

    pub async fn full_world() -> World {
        let w = world().await;
        w.mount_identity().await;
        w.mount_discovery().await;
        w.mount_par().await;
        w
    }
}

#[cfg(test)]
mod tests {
    use super::test_world::*;
    use super::*;
    use crate::oauth::http::client;
    use crate::oauth::http::test_util::{dpop_claims, DpopNonce};
    use serde_json::json;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, ResponseTemplate};

    const REDIRECT: &str = "http://127.0.0.1:43210/callback";

    #[test]
    fn handles_are_normalized_and_validated() {
        assert_eq!(normalize_handle(" @Alice.Bsky.Social ").unwrap(), "alice.bsky.social");
        assert_eq!(normalize_handle("a-b.c-d.example").unwrap(), "a-b.c-d.example");
        let long_label = format!("{}.example", "a".repeat(64));
        let too_long = format!("{}.example", ["abcdefghij"; 25].join("."));
        for bad in [
            "",
            "@",
            "nodot",
            "-a.example",
            "a-.example",
            "a..example",
            "a.123",
            "a.example.",
            "a b.example",
            &long_label,
            &too_long,
        ] {
            assert!(matches!(normalize_handle(bad), Err(AuthError::Invalid(_))), "{bad}");
        }
    }

    #[test]
    fn client_id_embeds_redirect_and_scope() {
        let id = client_id(REDIRECT, DEFAULT_SCOPE);
        assert_eq!(id, "http://localhost?redirect_uri=http%3A%2F%2F127.0.0.1%3A43210%2Fcallback&scope=atproto+transition%3Ageneric");
    }

    #[tokio::test]
    async fn resolves_handle_to_verified_identity() {
        let w = world().await;
        w.mount_identity().await;
        let id = resolve_identity(&client(), &w.cfg, "@Alice.Test").await.unwrap();
        assert_eq!(id.did, DID);
        assert_eq!(id.handle, HANDLE);
        assert_eq!(id.pds.as_str().trim_end_matches('/'), w.base());
    }

    #[tokio::test]
    async fn resolves_did_input_and_verifies_its_handle() {
        let w = world().await;
        w.mount_identity().await;
        let id = resolve_identity(&client(), &w.cfg, DID).await.unwrap();
        assert_eq!(id.handle, HANDLE);
    }

    #[tokio::test]
    async fn handle_not_claimed_by_did_document_is_rejected() {
        let w = world().await;
        Mock::given(path("/xrpc/com.atproto.identity.resolveHandle"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "did": DID })))
            .mount(&w.server)
            .await;
        Mock::given(path(format!("/{DID}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(w.did_doc("mallory.test")))
            .mount(&w.server)
            .await;
        let err = resolve_identity(&client(), &w.cfg, HANDLE).await.unwrap_err();
        assert!(matches!(err, AuthError::Invalid(_)), "{err:?}");
    }

    #[tokio::test]
    async fn did_document_problems_are_protocol_errors() {
        let w = world().await;
        Mock::given(path("/xrpc/com.atproto.identity.resolveHandle"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "did": DID })))
            .mount(&w.server)
            .await;
        let mut wrong_id = w.did_doc(HANDLE);
        wrong_id["id"] = json!("did:plc:someoneelse");
        Mock::given(path(format!("/{DID}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(wrong_id))
            .up_to_n_times(1)
            .mount(&w.server)
            .await;
        let mut no_pds = w.did_doc(HANDLE);
        no_pds["service"] = json!([]);
        Mock::given(path(format!("/{DID}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(no_pds))
            .mount(&w.server)
            .await;
        for _ in 0..2 {
            assert!(matches!(
                resolve_identity(&client(), &w.cfg, HANDLE).await,
                Err(AuthError::Protocol(_))
            ));
        }
    }

    #[tokio::test]
    async fn unknown_handle_is_invalid_input() {
        let w = world().await;
        Mock::given(path("/xrpc/com.atproto.identity.resolveHandle"))
            .respond_with(
                ResponseTemplate::new(400)
                    .set_body_json(json!({"error":"InvalidRequest","message":"Unable to resolve handle"})),
            )
            .mount(&w.server)
            .await;
        assert!(matches!(
            resolve_identity(&client(), &w.cfg, "nobody.test").await,
            Err(AuthError::Invalid(_))
        ));
    }

    #[tokio::test]
    async fn resolves_did_web() {
        let w = world().await;
        let port = Url::parse(&w.base()).unwrap().port().unwrap();
        let did = format!("did:web:127.0.0.1%3A{port}");
        let mut doc = w.did_doc("web.test");
        doc["id"] = json!(did);
        Mock::given(path("/.well-known/did.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(doc))
            .mount(&w.server)
            .await;
        Mock::given(path("/xrpc/com.atproto.identity.resolveHandle"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "did": did })))
            .mount(&w.server)
            .await;
        let id = resolve_identity(&client(), &w.cfg, &did).await.unwrap();
        assert_eq!(id.handle, "web.test");
    }

    #[tokio::test]
    async fn production_config_refuses_plain_http() {
        let w = world().await;
        w.mount_identity().await;
        let strict = AtprotoConfig {
            allow_insecure: false,
            ..w.cfg.clone()
        };
        assert!(resolve_identity(&client(), &strict, HANDLE).await.is_err());
    }

    #[tokio::test]
    async fn discovers_and_validates_auth_server() {
        let w = world().await;
        w.mount_discovery().await;
        let pds = Url::parse(&w.base()).unwrap();
        let s = discover_auth_server(&client(), &w.cfg, &pds).await.unwrap();
        assert_eq!(s.issuer, w.base());
        assert_eq!(s.par_endpoint.path(), "/oauth/par");
        assert_eq!(s.revocation_endpoint.unwrap().path(), "/oauth/revoke");
    }

    #[tokio::test]
    async fn rejects_unsafe_auth_server_metadata() {
        let mutations: Vec<(&str, Value)> = vec![
            ("issuer", json!("https://other.example")),
            ("dpop_signing_alg_values_supported", json!(["RS256"])),
            ("scopes_supported", json!(["openid"])),
            ("authorization_response_iss_parameter_supported", json!(false)),
            ("code_challenge_methods_supported", json!(["plain"])),
            ("token_endpoint_auth_methods_supported", json!(["private_key_jwt"])),
            ("pushed_authorization_request_endpoint", Value::Null),
            ("token_endpoint", json!("http://evil.example/token")),
        ];
        for (field, value) in mutations {
            let w = world().await;
            let mut meta = w.as_metadata();
            meta[field] = value;
            Mock::given(path("/.well-known/oauth-protected-resource"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "authorization_servers": [w.base()] })))
                .mount(&w.server)
                .await;
            Mock::given(path("/.well-known/oauth-authorization-server"))
                .respond_with(ResponseTemplate::new(200).set_body_json(meta))
                .mount(&w.server)
                .await;
            let pds = Url::parse(&w.base()).unwrap();
            let r = discover_auth_server(&client(), &w.cfg, &pds).await;
            assert!(matches!(r, Err(AuthError::Protocol(_))), "{field}: {r:?}");
        }
    }

    #[tokio::test]
    async fn start_login_pushes_request_with_pkce_state_and_dpop() {
        let w = world().await;
        w.mount_identity().await;
        w.mount_discovery().await;
        // The PAR endpoint demands a nonce first.
        Mock::given(method("POST"))
            .and(path("/oauth/par"))
            .and(DpopNonce(None))
            .respond_with(
                ResponseTemplate::new(400)
                    .insert_header("dpop-nonce", "as-n1")
                    .set_body_json(json!({"error":"use_dpop_nonce"})),
            )
            .mount(&w.server)
            .await;
        Mock::given(method("POST"))
            .and(path("/oauth/par"))
            .and(DpopNonce(Some("as-n1")))
            .and(body_string_contains("code_challenge_method=S256"))
            .and(body_string_contains("response_type=code"))
            .and(body_string_contains("login_hint=alice.test"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({"request_uri":"urn:req-9","expires_in":299})))
            .expect(1)
            .mount(&w.server)
            .await;
        let nonces = NonceStore::default();
        let p = start_login(&client(), &w.cfg, &nonces, HANDLE, REDIRECT).await.unwrap();
        assert_eq!(p.identity.did, DID);
        assert_eq!(p.redirect_uri, REDIRECT);
        assert_eq!(p.client_id, client_id(REDIRECT, DEFAULT_SCOPE));
        let q: std::collections::HashMap<_, _> = p.authorize_url.query_pairs().into_owned().collect();
        assert_eq!(q["request_uri"], "urn:req-9");
        assert_eq!(q["client_id"], p.client_id);
        assert_eq!(q.len(), 2, "only client_id and request_uri go through the browser");

        let reqs = w.server.received_requests().await.unwrap();
        let par = reqs.iter().rev().find(|r| r.url.path() == "/oauth/par").unwrap();
        let form: std::collections::HashMap<_, _> = url::form_urlencoded::parse(&par.body).into_owned().collect();
        assert_eq!(form["code_challenge"], p.pkce.challenge());
        assert_eq!(form["state"], p.state.value());
        assert_eq!(form["redirect_uri"], REDIRECT);
        assert_eq!(form["scope"], DEFAULT_SCOPE);
        assert!(
            !form.contains_key("code_verifier"),
            "verifier never leaves before the token request"
        );
        assert_eq!(dpop_claims(par)["htu"], format!("{}/oauth/par", w.base()));
    }

    #[tokio::test]
    async fn par_failure_is_a_protocol_error() {
        let w = world().await;
        w.mount_identity().await;
        w.mount_discovery().await;
        Mock::given(path("/oauth/par"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error":"invalid_request"})))
            .mount(&w.server)
            .await;
        let r = start_login(&client(), &w.cfg, &NonceStore::default(), HANDLE, REDIRECT).await;
        assert!(matches!(r, Err(AuthError::Protocol(_))));
    }

    async fn pending(w: &World) -> PendingLogin {
        start_login(&client(), &w.cfg, &NonceStore::default(), HANDLE, REDIRECT)
            .await
            .unwrap()
    }

    fn callback(code: &str, iss: Option<&str>) -> CallbackParams {
        CallbackParams {
            code: SecretString::new(code),
            iss: iss.map(str::to_owned),
        }
    }

    #[tokio::test]
    async fn finish_login_exchanges_code_with_verifier() {
        let w = full_world().await;
        let p = pending(&w).await;
        Mock::given(method("POST"))
            .and(path("/oauth/token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("code=the-code"))
            .and(body_string_contains(format!(
                "code_verifier={}",
                p.pkce.verifier().expose()
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(w.token_response(DID)))
            .expect(1)
            .mount(&w.server)
            .await;
        let t = finish_login(
            &client(),
            &NonceStore::default(),
            &p,
            callback("the-code", Some(&w.base())),
        )
        .await
        .unwrap();
        assert_eq!(t.access.expose(), "at-1");
        assert_eq!(t.refresh.unwrap().expose(), "rt-1");
        assert_eq!(t.sub, DID);
        let remaining = (t.expires_at - OffsetDateTime::now_utc()).whole_seconds();
        assert!((1790..=1800).contains(&remaining), "{remaining}");
    }

    #[tokio::test]
    async fn finish_login_rejects_wrong_or_missing_issuer_before_any_token_request() {
        let w = full_world().await;
        let p = pending(&w).await;
        Mock::given(path("/oauth/token"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&w.server)
            .await;
        for iss in [Some("https://evil.example"), None] {
            let r = finish_login(&client(), &NonceStore::default(), &p, callback("c", iss)).await;
            assert!(matches!(r, Err(AuthError::Protocol(_))), "{iss:?}");
        }
    }

    #[tokio::test]
    async fn finish_login_rejects_bad_token_responses() {
        for (field, value) in [
            ("sub", json!("did:plc:mallory")),
            ("token_type", json!("Bearer")),
            ("scope", json!("openid")),
        ] {
            let w = full_world().await;
            let p = pending(&w).await;
            let mut body = w.token_response(DID);
            body[field] = value;
            Mock::given(path("/oauth/token"))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .mount(&w.server)
                .await;
            let r = finish_login(&client(), &NonceStore::default(), &p, callback("c", Some(&w.base()))).await;
            assert!(matches!(r, Err(AuthError::Protocol(_))), "{field}");
        }
    }

    async fn server_and_key(w: &World) -> (AuthServer, DpopKey) {
        let pds = Url::parse(&w.base()).unwrap();
        (
            discover_auth_server(&client(), &w.cfg, &pds).await.unwrap(),
            DpopKey::generate(),
        )
    }

    #[tokio::test]
    async fn refresh_rotates_tokens() {
        let w = full_world().await;
        let (server, key) = server_and_key(&w).await;
        let mut body = w.token_response(DID);
        body["access_token"] = json!("at-2");
        body["refresh_token"] = json!("rt-2");
        Mock::given(path("/oauth/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .and(body_string_contains("refresh_token=rt-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&w.server)
            .await;
        let t = refresh(
            &client(),
            &NonceStore::default(),
            &server,
            "cid",
            &key,
            &SecretString::new("rt-1"),
            DID,
        )
        .await
        .unwrap();
        assert_eq!(t.access.expose(), "at-2");
        assert_eq!(t.refresh.unwrap().expose(), "rt-2");
    }

    #[tokio::test]
    async fn refresh_invalid_grant_means_reconnect() {
        let w = full_world().await;
        let (server, key) = server_and_key(&w).await;
        Mock::given(path("/oauth/token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error":"invalid_grant"})))
            .mount(&w.server)
            .await;
        let r = refresh(
            &client(),
            &NonceStore::default(),
            &server,
            "cid",
            &key,
            &SecretString::new("rt-1"),
            DID,
        )
        .await;
        assert_eq!(r.unwrap_err(), AuthError::InvalidGrant);
    }

    #[tokio::test]
    async fn refresh_server_error_is_not_reauth() {
        let w = full_world().await;
        let (server, key) = server_and_key(&w).await;
        Mock::given(path("/oauth/token"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&w.server)
            .await;
        let r = refresh(
            &client(),
            &NonceStore::default(),
            &server,
            "cid",
            &key,
            &SecretString::new("rt-1"),
            DID,
        )
        .await;
        assert!(matches!(r, Err(AuthError::Network(_))), "{r:?}");
    }

    #[tokio::test]
    async fn revoke_posts_token() {
        let w = full_world().await;
        let (server, key) = server_and_key(&w).await;
        Mock::given(method("POST"))
            .and(path("/oauth/revoke"))
            .and(body_string_contains("token=rt-1"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&w.server)
            .await;
        revoke(
            &client(),
            &NonceStore::default(),
            &server,
            "cid",
            &key,
            &SecretString::new("rt-1"),
        )
        .await
        .unwrap();
        let no_endpoint = AuthServer {
            revocation_endpoint: None,
            ..server
        };
        revoke(
            &client(),
            &NonceStore::default(),
            &no_endpoint,
            "cid",
            &key,
            &SecretString::new("x"),
        )
        .await
        .unwrap();
    }
}
