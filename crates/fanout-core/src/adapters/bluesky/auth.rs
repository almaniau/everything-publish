//! Bluesky account connection (OAuth through the system browser and a loopback redirect),
//! persistence (tokens and DPoP key in the keychain, endpoints in SQLite), and refresh.

use std::sync::{Arc, Mutex};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::api::Session;
use crate::accounts::{self, AccountStatus, AccountTokens, ConnectedAccount, NewAccount};
use crate::adapters::PublishError;
use crate::db::Db;
use crate::error::{CoreError, CoreResult};
use crate::oauth::atproto::{self, AtprotoConfig, AuthError, AuthServer, Identity, Tokens};
use crate::oauth::browser::{check_authorization_url, Browser};
use crate::oauth::dpop::{DpopKey, NonceStore};
use crate::oauth::loopback::{LoopbackConfig, LoopbackListener, RedirectPort};
use crate::platform::PlatformId;
use crate::secrets::{SecretKey, SecretStore, SecretString};

/// Refresh when the access token expires within this window.
pub const REFRESH_MARGIN: time::Duration = time::Duration::minutes(5);

/// Non-secret metadata stored in `connected_account.auth_meta_json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthMeta {
    pub server: AuthServer,
    pub client_id: String,
}

#[derive(Debug)]
pub struct Connected {
    pub identity: Identity,
    pub meta: AuthMeta,
    pub dpop: DpopKey,
    pub tokens: Tokens,
}

#[derive(Debug)]
pub struct StoredSession {
    pub session: Session,
    pub meta: AuthMeta,
    pub refresh: Option<SecretString>,
    pub expires_at: Option<OffsetDateTime>,
}

/// Full interactive connect. The listener is bound before the authorization request so the
/// redirect URI carries the real port.
pub async fn connect(
    http: &Client,
    cfg: &AtprotoConfig,
    nonces: &NonceStore,
    browser: &dyn Browser,
    loopback: &LoopbackConfig,
    cancel: CancellationToken,
    input: &str,
) -> Result<Connected, AuthError> {
    let listener = LoopbackListener::bind(RedirectPort::Random).await?;
    let redirect_uri = listener.redirect_uri();
    let pending = atproto::start_login(http, cfg, nonces, input, &redirect_uri).await?;
    let url = check_authorization_url(pending.authorize_url.as_str(), cfg.allow_insecure)
        .map_err(|e| AuthError::Invalid(e.to_string()))?;
    browser
        .open(&url)
        .map_err(|e| AuthError::Invalid(format!("Could not open your web browser ({e}).")))?;
    let callback = listener.wait(&pending.state, loopback, cancel).await?;
    let tokens = atproto::finish_login(http, nonces, &pending, callback).await?;
    let atproto::PendingLogin {
        identity,
        server,
        dpop,
        client_id,
        ..
    } = pending;
    Ok(Connected {
        identity,
        meta: AuthMeta { server, client_id },
        dpop,
        tokens,
    })
}

fn rfc3339(t: OffsetDateTime) -> Option<String> {
    t.format(&time::format_description::well_known::Rfc3339).ok()
}

pub fn save(db: &mut Db, secrets: &dyn SecretStore, c: &Connected) -> CoreResult<ConnectedAccount> {
    let new = NewAccount {
        platform: PlatformId::Bluesky,
        credential_id: None,
        remote_account_id: c.identity.did.clone(),
        handle: c.identity.handle.clone(),
        display_name: None,
        server_url: Some(c.identity.pds.to_string()),
        scopes_granted: c.tokens.scope.split_whitespace().map(str::to_owned).collect(),
        access_expires_at: rfc3339(c.tokens.expires_at),
        refresh_expires_at: None,
    };
    let tokens = AccountTokens {
        access: c.tokens.access.clone(),
        refresh: c.tokens.refresh.clone(),
        dpop_key: Some(c.dpop.to_secret()),
        app_password: None,
    };
    let account = accounts::upsert_connected(db, secrets, new, &tokens)?;
    let meta = serde_json::to_string(&c.meta).map_err(|e| CoreError::Invalid(e.to_string()))?;
    accounts::set_auth_meta(db, account.id, &meta)?;
    Ok(account)
}

pub fn load(db: &Db, secrets: &dyn SecretStore, id: Uuid) -> CoreResult<StoredSession> {
    let account = accounts::get(db, id)?;
    let reconnect = || CoreError::NotFound("The Bluesky sign-in is missing. Reconnect the account.".into());
    if account.status == AccountStatus::Disconnected || account.platform != PlatformId::Bluesky {
        return Err(reconnect());
    }
    let meta: AuthMeta = accounts::auth_meta(db, id)?
        .and_then(|m| serde_json::from_str(&m).ok())
        .ok_or_else(reconnect)?;
    let access = secrets.get(&SecretKey::AccessToken(id))?.ok_or_else(reconnect)?;
    let dpop = DpopKey::from_secret(&secrets.get(&SecretKey::DpopKey(id))?.ok_or_else(reconnect)?)?;
    let refresh = secrets.get(&SecretKey::RefreshToken(id))?;
    let pds = account
        .server_url
        .as_deref()
        .and_then(|u| url::Url::parse(u).ok())
        .ok_or_else(reconnect)?;
    let expires_at = account
        .access_expires_at
        .as_deref()
        .and_then(|t| OffsetDateTime::parse(t, &time::format_description::well_known::Rfc3339).ok());
    Ok(StoredSession {
        session: Session {
            did: account.remote_account_id,
            pds,
            access,
            dpop: Arc::new(dpop),
        },
        meta,
        refresh,
        expires_at,
    })
}

fn lock_db(db: &Mutex<Db>) -> Result<std::sync::MutexGuard<'_, Db>, PublishError> {
    db.lock()
        .map_err(|_| PublishError::Transient("the local database is unavailable".into()))
}

fn park(db: &Mutex<Db>, id: Uuid) {
    if let Ok(db) = db.lock() {
        if let Err(e) = accounts::set_status(&db, id, AccountStatus::NeedsReauth) {
            tracing::warn!(error = %e, "could not mark account for reconnect");
        }
    }
}

fn core_to_publish(e: CoreError) -> PublishError {
    match e {
        CoreError::NotFound(_) | CoreError::Invalid(_) => PublishError::NeedsReauth,
        other => PublishError::Transient(other.to_string()),
    }
}

/// A session whose access token is valid for at least [`REFRESH_MARGIN`]; refreshes (and
/// rotates stored tokens) when needed or when `force` is set. A rejected refresh marks the
/// account `needs_reauth`.
pub async fn fresh_session(
    http: &Client,
    nonces: &NonceStore,
    db: &Mutex<Db>,
    secrets: &dyn SecretStore,
    id: Uuid,
    force: bool,
) -> Result<Session, PublishError> {
    let stored = {
        let guard = lock_db(db)?;
        load(&guard, secrets, id).map_err(core_to_publish)?
    };
    let fresh = stored
        .expires_at
        .is_some_and(|e| e - REFRESH_MARGIN > OffsetDateTime::now_utc());
    if fresh && !force {
        return Ok(stored.session);
    }
    let Some(refresh_token) = stored.refresh else {
        park(db, id);
        return Err(PublishError::NeedsReauth);
    };
    let session = stored.session;
    let result = atproto::refresh(
        http,
        nonces,
        &stored.meta.server,
        &stored.meta.client_id,
        &session.dpop,
        &refresh_token,
        &session.did,
    )
    .await;
    match result {
        Ok(tokens) => {
            let new_tokens = AccountTokens {
                access: tokens.access.clone(),
                refresh: tokens.refresh.or(Some(refresh_token)),
                dpop_key: Some(session.dpop.to_secret()),
                app_password: None,
            };
            let guard = lock_db(db)?;
            accounts::store_tokens(&guard, secrets, id, &new_tokens, rfc3339(tokens.expires_at))
                .map_err(|e| PublishError::Transient(e.to_string()))?;
            Ok(Session {
                access: tokens.access,
                ..session
            })
        }
        Err(AuthError::Network(m)) => Err(PublishError::Transient(format!("could not reach {m}"))),
        Err(e) => {
            tracing::info!(error = %e, "Bluesky refresh rejected; account needs reconnect");
            park(db, id);
            Err(PublishError::NeedsReauth)
        }
    }
}

/// Best-effort remote revocation, then local removal of every secret.
pub async fn disconnect(
    http: &Client,
    nonces: &NonceStore,
    db: &Mutex<Db>,
    secrets: &dyn SecretStore,
    id: Uuid,
) -> CoreResult<()> {
    let poisoned = || CoreError::Invalid("the local database is unavailable".into());
    let stored = {
        let guard = db.lock().map_err(|_| poisoned())?;
        accounts::get(&guard, id)?;
        load(&guard, secrets, id)
    };
    if let Ok(s) = stored {
        if let Some(token) = s.refresh.as_ref() {
            let revoked =
                atproto::revoke(http, nonces, &s.meta.server, &s.meta.client_id, &s.session.dpop, token).await;
            if let Err(e) = revoked {
                tracing::warn!(error = %e, "Bluesky token revocation failed; removing local sign-in anyway");
            }
        }
    }
    let mut guard = db.lock().map_err(|_| poisoned())?;
    accounts::disconnect(&mut guard, secrets, id)
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use crate::oauth::atproto::test_world::{World, DID, HANDLE};
    use url::Url;

    pub fn connected(world: &World, expires_in_secs: i64) -> Connected {
        let base = Url::parse(&world.base()).unwrap();
        let server = AuthServer {
            issuer: world.base(),
            authorization_endpoint: base.join("/oauth/authorize").unwrap(),
            token_endpoint: base.join("/oauth/token").unwrap(),
            par_endpoint: base.join("/oauth/par").unwrap(),
            revocation_endpoint: Some(base.join("/oauth/revoke").unwrap()),
        };
        Connected {
            identity: Identity {
                did: DID.into(),
                handle: HANDLE.into(),
                pds: base,
            },
            meta: AuthMeta {
                server,
                client_id: "http://localhost?redirect_uri=x".into(),
            },
            dpop: DpopKey::generate(),
            tokens: Tokens {
                access: SecretString::new("at-1"),
                refresh: Some(SecretString::new("rt-1")),
                expires_at: OffsetDateTime::now_utc() + time::Duration::seconds(expires_in_secs),
                scope: "atproto transition:generic".into(),
                sub: DID.into(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::connected;
    use super::*;
    use crate::oauth::atproto::test_world::{world, DID, HANDLE};
    use crate::oauth::browser::testing::RecordingBrowser;
    use crate::oauth::http::client;
    use crate::secrets::MemorySecretStore;
    use serde_json::json;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::time::Duration;
    use url::Url;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, Request, ResponseTemplate};

    /// PAR responder that remembers the `state` so the fake browser can complete the redirect.
    struct CapturePar(Arc<Mutex<Option<String>>>);

    impl wiremock::Respond for CapturePar {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let form: HashMap<String, String> = url::form_urlencoded::parse(&req.body).into_owned().collect();
            *self.0.lock().unwrap() = form.get("state").cloned();
            ResponseTemplate::new(201).set_body_json(json!({"request_uri":"urn:req","expires_in":299}))
        }
    }

    /// Plays the user: follows the authorization URL by hitting the loopback redirect.
    struct RedirectingBrowser {
        state: Arc<Mutex<Option<String>>>,
        iss: String,
        opened: Mutex<Vec<Url>>,
    }

    impl Browser for RedirectingBrowser {
        fn open(&self, url: &Url) -> Result<(), String> {
            self.opened.lock().unwrap().push(url.clone());
            let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
            let client_id = Url::parse(&q["client_id"]).unwrap();
            let redirect: HashMap<String, String> = client_id.query_pairs().into_owned().collect();
            let redirect = Url::parse(&redirect["redirect_uri"]).unwrap();
            let port = redirect.port().unwrap();
            let state = self.state.lock().unwrap().clone().unwrap();
            let target = format!(
                "/callback?code=auth-code&state={}&iss={}",
                state,
                url::form_urlencoded::byte_serialize(self.iss.as_bytes()).collect::<String>()
            );
            std::thread::spawn(move || {
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(s, "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").unwrap();
                let mut out = String::new();
                let _ = s.read_to_string(&mut out);
            });
            Ok(())
        }
    }

    fn loopback() -> LoopbackConfig {
        LoopbackConfig {
            timeout: Duration::from_secs(5),
            read_timeout: Duration::from_millis(500),
            max_bad_requests: 3,
        }
    }

    #[tokio::test]
    async fn connect_runs_the_whole_browser_round_trip() {
        let w = world().await;
        w.mount_identity().await;
        w.mount_discovery().await;
        let state = Arc::new(Mutex::new(None));
        Mock::given(method("POST"))
            .and(path("/oauth/par"))
            .respond_with(CapturePar(state.clone()))
            .mount(&w.server)
            .await;
        Mock::given(method("POST"))
            .and(path("/oauth/token"))
            .and(body_string_contains("code=auth-code"))
            .respond_with(ResponseTemplate::new(200).set_body_json(w.token_response(DID)))
            .expect(1)
            .mount(&w.server)
            .await;
        let browser = RedirectingBrowser {
            state,
            iss: w.base(),
            opened: Mutex::new(vec![]),
        };
        let c = connect(
            &client(),
            &w.cfg,
            &NonceStore::default(),
            &browser,
            &loopback(),
            CancellationToken::new(),
            HANDLE,
        )
        .await
        .unwrap();
        assert_eq!(c.identity.did, DID);
        assert_eq!(c.tokens.access.expose(), "at-1");
        assert_eq!(c.meta.server.issuer, w.base());
        assert!(c
            .meta
            .client_id
            .starts_with("http://localhost?redirect_uri=http%3A%2F%2F127.0.0.1%3A"));
        assert_eq!(browser.opened.lock().unwrap()[0].path(), "/oauth/authorize");
    }

    #[tokio::test]
    async fn connect_reports_browser_failure_and_cancellation() {
        let w = world().await;
        w.mount_identity().await;
        w.mount_discovery().await;
        w.mount_par().await;
        let failing = RecordingBrowser {
            fail: true,
            ..Default::default()
        };
        let r = connect(
            &client(),
            &w.cfg,
            &NonceStore::default(),
            &failing,
            &loopback(),
            CancellationToken::new(),
            HANDLE,
        )
        .await;
        assert!(matches!(r, Err(AuthError::Invalid(_))), "{r:?}");

        let silent = RecordingBrowser::default();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let r = connect(
            &client(),
            &w.cfg,
            &NonceStore::default(),
            &silent,
            &loopback(),
            cancel,
            HANDLE,
        )
        .await;
        assert_eq!(
            r.unwrap_err(),
            AuthError::Loopback(crate::oauth::loopback::LoopbackError::Canceled)
        );
    }

    #[tokio::test]
    async fn save_puts_secrets_in_keychain_and_endpoints_in_db() {
        let w = world().await;
        let (mut db, secrets) = (Db::open_in_memory().unwrap(), MemorySecretStore::new());
        let c = connected(&w, 1800);
        let acct = save(&mut db, &secrets, &c).unwrap();
        assert_eq!(
            (acct.platform, acct.handle.as_str(), acct.remote_account_id.as_str()),
            (PlatformId::Bluesky, HANDLE, DID)
        );
        assert_eq!(
            secrets.get(&SecretKey::AccessToken(acct.id)).unwrap().unwrap().expose(),
            "at-1"
        );
        assert_eq!(
            secrets
                .get(&SecretKey::RefreshToken(acct.id))
                .unwrap()
                .unwrap()
                .expose(),
            "rt-1"
        );
        let meta = accounts::auth_meta(&db, acct.id).unwrap().unwrap();
        assert!(!meta.contains("at-1") && !meta.contains("rt-1"), "no tokens in SQLite");
        let stored = load(&db, &secrets, acct.id).unwrap();
        assert_eq!(stored.session.dpop.public_jwk(), c.dpop.public_jwk());
        assert_eq!(stored.session.pds, c.identity.pds);
        assert_eq!(stored.meta, c.meta);
        assert!(stored.expires_at.is_some());
    }

    #[tokio::test]
    async fn load_fails_for_disconnected_or_unknown_accounts() {
        let w = world().await;
        let (mut db, secrets) = (Db::open_in_memory().unwrap(), MemorySecretStore::new());
        assert!(matches!(
            load(&db, &secrets, crate::ids::new_id()),
            Err(CoreError::NotFound(_))
        ));
        let acct = save(&mut db, &secrets, &connected(&w, 1800)).unwrap();
        accounts::disconnect(&mut db, &secrets, acct.id).unwrap();
        assert!(load(&db, &secrets, acct.id).is_err());
    }

    async fn saved(
        expires_in: i64,
    ) -> (
        crate::oauth::atproto::test_world::World,
        Mutex<Db>,
        MemorySecretStore,
        Uuid,
    ) {
        let w = world().await;
        let (mut db, secrets) = (Db::open_in_memory().unwrap(), MemorySecretStore::new());
        let id = save(&mut db, &secrets, &connected(&w, expires_in)).unwrap().id;
        (w, Mutex::new(db), secrets, id)
    }

    #[tokio::test]
    async fn fresh_token_is_used_without_network() {
        let (w, db, secrets, id) = saved(3600).await;
        let s = fresh_session(&client(), &NonceStore::default(), &db, &secrets, id, false)
            .await
            .unwrap();
        assert_eq!(s.access.expose(), "at-1");
        assert!(w.server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn expiring_token_is_refreshed_and_rotated() {
        let (w, db, secrets, id) = saved(60).await;
        let mut body = w.token_response(DID);
        body["access_token"] = json!("at-2");
        body["refresh_token"] = json!("rt-2");
        Mock::given(path("/oauth/token"))
            .and(body_string_contains("refresh_token=rt-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(&w.server)
            .await;
        let s = fresh_session(&client(), &NonceStore::default(), &db, &secrets, id, false)
            .await
            .unwrap();
        assert_eq!(s.access.expose(), "at-2");
        assert_eq!(
            secrets.get(&SecretKey::RefreshToken(id)).unwrap().unwrap().expose(),
            "rt-2"
        );
        assert!(secrets.get(&SecretKey::DpopKey(id)).unwrap().is_some(), "DPoP key kept");
    }

    #[tokio::test]
    async fn rejected_refresh_marks_account_for_reconnect() {
        let (w, db, secrets, id) = saved(3600).await;
        Mock::given(path("/oauth/token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error":"invalid_grant"})))
            .mount(&w.server)
            .await;
        let r = fresh_session(&client(), &NonceStore::default(), &db, &secrets, id, true).await;
        assert_eq!(r.unwrap_err(), PublishError::NeedsReauth);
        assert_eq!(
            accounts::get(&db.lock().unwrap(), id).unwrap().status,
            AccountStatus::NeedsReauth
        );
    }

    #[tokio::test]
    async fn refresh_network_failure_is_transient() {
        let (w, db, secrets, id) = saved(3600).await;
        Mock::given(path("/oauth/token"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&w.server)
            .await;
        let r = fresh_session(&client(), &NonceStore::default(), &db, &secrets, id, true).await;
        assert!(matches!(r, Err(PublishError::Transient(_))));
        assert_eq!(
            accounts::get(&db.lock().unwrap(), id).unwrap().status,
            AccountStatus::Active
        );
    }

    #[tokio::test]
    async fn disconnect_revokes_then_deletes_secrets_even_if_revocation_fails() {
        let (w, db, secrets, id) = saved(3600).await;
        Mock::given(path("/oauth/revoke"))
            .respond_with(ResponseTemplate::new(500))
            .expect(1)
            .mount(&w.server)
            .await;
        disconnect(&client(), &NonceStore::default(), &db, &secrets, id)
            .await
            .unwrap();
        assert!(secrets.is_empty());
        assert_eq!(
            accounts::get(&db.lock().unwrap(), id).unwrap().status,
            AccountStatus::Disconnected
        );
    }
}
