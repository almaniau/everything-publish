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
pub fn normalize_handle(_input: &str) -> Result<String, AuthError> {
    todo!()
}

/// Loopback client id: `http://localhost?redirect_uri=..&scope=..` (no client metadata document).
pub fn client_id(_redirect_uri: &str, _scope: &str) -> String {
    todo!()
}

pub async fn resolve_identity(_http: &Client, _cfg: &AtprotoConfig, _input: &str) -> Result<Identity, AuthError> {
    todo!()
}

pub async fn discover_auth_server(_http: &Client, _cfg: &AtprotoConfig, _pds: &Url) -> Result<AuthServer, AuthError> {
    todo!()
}

/// Resolve, discover, and push the authorization request. Open `authorize_url` next.
pub async fn start_login(
    _http: &Client,
    _cfg: &AtprotoConfig,
    _nonces: &NonceStore,
    _input: &str,
    _redirect_uri: &str,
) -> Result<PendingLogin, AuthError> {
    let _ = (Method::POST, StatusCode::OK, Body::Empty, Value::Null);
    let _ = (dpop_send, get_json, check_endpoint);
    todo!()
}

/// Verify the callback's issuer, exchange the code, and check the token subject.
pub async fn finish_login(
    _http: &Client,
    _nonces: &NonceStore,
    _pending: &PendingLogin,
    _callback: CallbackParams,
) -> Result<Tokens, AuthError> {
    todo!()
}

/// Exchange a refresh token. Refresh tokens rotate: store the new one.
pub async fn refresh(
    _http: &Client,
    _nonces: &NonceStore,
    _server: &AuthServer,
    _client_id: &str,
    _dpop: &DpopKey,
    _refresh_token: &SecretString,
    _expected_sub: &str,
) -> Result<Tokens, AuthError> {
    todo!()
}

/// Best-effort token revocation (RFC 7009). Errors are reported but callers continue.
pub async fn revoke(
    _http: &Client,
    _nonces: &NonceStore,
    _server: &AuthServer,
    _client_id: &str,
    _dpop: &DpopKey,
    _token: &SecretString,
) -> Result<(), AuthError> {
    todo!()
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
                .respond_with(
                    ResponseTemplate::new(201).set_body_json(json!({ "request_uri": "urn:ietf:params:oauth:request_uri:req-1", "expires_in": 299 })),
                )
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
        for bad in ["", "@", "nodot", "-a.example", "a-.example", "a..example", "a.123", "a.example.", "a b.example", &long_label, &too_long] {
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
            assert!(matches!(resolve_identity(&client(), &w.cfg, HANDLE).await, Err(AuthError::Protocol(_))));
        }
    }

    #[tokio::test]
    async fn unknown_handle_is_invalid_input() {
        let w = world().await;
        Mock::given(path("/xrpc/com.atproto.identity.resolveHandle"))
            .respond_with(
                ResponseTemplate::new(400).set_body_json(json!({"error":"InvalidRequest","message":"Unable to resolve handle"})),
            )
            .mount(&w.server)
            .await;
        assert!(matches!(resolve_identity(&client(), &w.cfg, "nobody.test").await, Err(AuthError::Invalid(_))));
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
        let strict = AtprotoConfig { allow_insecure: false, ..w.cfg.clone() };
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
                ResponseTemplate::new(400).insert_header("dpop-nonce", "as-n1").set_body_json(json!({"error":"use_dpop_nonce"})),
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
        assert!(!form.contains_key("code_verifier"), "verifier never leaves before the token request");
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
        start_login(&client(), &w.cfg, &NonceStore::default(), HANDLE, REDIRECT).await.unwrap()
    }

    fn callback(code: &str, iss: Option<&str>) -> CallbackParams {
        CallbackParams { code: SecretString::new(code), iss: iss.map(str::to_owned) }
    }

    #[tokio::test]
    async fn finish_login_exchanges_code_with_verifier() {
        let w = full_world().await;
        let p = pending(&w).await;
        Mock::given(method("POST"))
            .and(path("/oauth/token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("code=the-code"))
            .and(body_string_contains(format!("code_verifier={}", p.pkce.verifier().expose())))
            .respond_with(ResponseTemplate::new(200).set_body_json(w.token_response(DID)))
            .expect(1)
            .mount(&w.server)
            .await;
        let t = finish_login(&client(), &NonceStore::default(), &p, callback("the-code", Some(&w.base()))).await.unwrap();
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
        Mock::given(path("/oauth/token")).respond_with(ResponseTemplate::new(200)).expect(0).mount(&w.server).await;
        for iss in [Some("https://evil.example"), None] {
            let r = finish_login(&client(), &NonceStore::default(), &p, callback("c", iss)).await;
            assert!(matches!(r, Err(AuthError::Protocol(_))), "{iss:?}");
        }
    }

    #[tokio::test]
    async fn finish_login_rejects_bad_token_responses() {
        for (field, value) in [("sub", json!("did:plc:mallory")), ("token_type", json!("Bearer")), ("scope", json!("openid"))] {
            let w = full_world().await;
            let p = pending(&w).await;
            let mut body = w.token_response(DID);
            body[field] = value;
            Mock::given(path("/oauth/token")).respond_with(ResponseTemplate::new(200).set_body_json(body)).mount(&w.server).await;
            let r = finish_login(&client(), &NonceStore::default(), &p, callback("c", Some(&w.base()))).await;
            assert!(matches!(r, Err(AuthError::Protocol(_))), "{field}");
        }
    }

    async fn server_and_key(w: &World) -> (AuthServer, DpopKey) {
        let pds = Url::parse(&w.base()).unwrap();
        (discover_auth_server(&client(), &w.cfg, &pds).await.unwrap(), DpopKey::generate())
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
        let t = refresh(&client(), &NonceStore::default(), &server, "cid", &key, &SecretString::new("rt-1"), DID)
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
        let r = refresh(&client(), &NonceStore::default(), &server, "cid", &key, &SecretString::new("rt-1"), DID).await;
        assert_eq!(r.unwrap_err(), AuthError::InvalidGrant);
    }

    #[tokio::test]
    async fn refresh_server_error_is_not_reauth() {
        let w = full_world().await;
        let (server, key) = server_and_key(&w).await;
        Mock::given(path("/oauth/token")).respond_with(ResponseTemplate::new(503)).mount(&w.server).await;
        let r = refresh(&client(), &NonceStore::default(), &server, "cid", &key, &SecretString::new("rt-1"), DID).await;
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
        revoke(&client(), &NonceStore::default(), &server, "cid", &key, &SecretString::new("rt-1")).await.unwrap();
        let no_endpoint = AuthServer { revocation_endpoint: None, ..server };
        revoke(&client(), &NonceStore::default(), &no_endpoint, "cid", &key, &SecretString::new("x")).await.unwrap();
    }
}
