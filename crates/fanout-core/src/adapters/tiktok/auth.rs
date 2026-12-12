//! TikTok sign-in (Login Kit for Desktop), user lookup, token refresh, and disconnect.
//! Tokens live only in the keychain (`acct:<id>:access`, `acct:<id>:refresh`). TikTok rotates
//! the refresh token on every refresh, so the new one is always stored.

use std::sync::Mutex;

use reqwest::Client;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use uuid::Uuid;

use super::Endpoints;
use crate::accounts::{self, AccountStatus, AccountTokens, ConnectedAccount, NewAccount};
use crate::adapters::PublishError;
use crate::credentials;
use crate::db::Db;
use crate::error::{CoreError, CoreResult};
use crate::oauth::atproto::AuthError;
use crate::oauth::browser::Browser;
use crate::oauth::http::read_json;
use crate::oauth::loopback::{CancellationToken, LoopbackConfig};
use crate::oauth::oauth2::{self, OAuthClient, TokenSet};
use crate::platform::PlatformId;
use crate::secrets::{SecretKey, SecretStore, SecretString};

/// Refresh when the access token (valid 24 h) has less than this left.
pub const REFRESH_MARGIN: time::Duration = time::Duration::minutes(5);

#[derive(Debug, Clone)]
pub struct User {
    pub open_id: String,
    pub display_name: String,
}

#[derive(Debug)]
pub struct Connected {
    pub credential_id: Uuid,
    pub user: User,
    pub tokens: TokenSet,
}

/// The TikTok client for `credential_id`: must be a TikTok credential with a secret.
pub fn load_client(db: &Db, secrets: &dyn SecretStore, credential_id: Uuid) -> CoreResult<OAuthClient> {
    let cred = credentials::get(db, credential_id)?;
    if cred.platform != PlatformId::Tiktok {
        return Err(CoreError::Invalid("That client is not a TikTok client.".into()));
    }
    let secret = credentials::read_secret(db, secrets, credential_id)?
        .ok_or_else(|| CoreError::Invalid("The TikTok client secret is missing. Add it in Settings.".into()))?;
    Ok(OAuthClient {
        id: cred.client_id,
        secret: Some(secret),
    })
}

fn granted(scope: &str) -> Vec<String> {
    scope
        .split([',', ' '])
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

async fn fetch_user(http: &Client, endpoints: &Endpoints, access: &SecretString) -> Result<User, AuthError> {
    let mut url = endpoints
        .api("user/info/")
        .map_err(|_| AuthError::Invalid("bad TikTok API address".into()))?;
    url.query_pairs_mut().append_pair("fields", "open_id,display_name");
    let resp = http
        .get(url)
        .bearer_auth(access.expose())
        .header("accept", "application/json")
        .send()
        .await
        .map_err(|_| AuthError::Network("open.tiktokapis.com".into()))?;
    let status = resp.status();
    let body = read_json(resp).await?;
    let code = body.pointer("/error/code").and_then(|c| c.as_str()).unwrap_or("ok");
    if !status.is_success() || code != "ok" {
        return Err(AuthError::Protocol(format!("user lookup returned {status} {code}")));
    }
    let text = |p: &str| body.pointer(p).and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let open_id = text("/data/user/open_id").ok_or_else(|| AuthError::Protocol("user without an open_id".into()))?;
    Ok(User {
        open_id: open_id.to_owned(),
        display_name: text("/data/user/display_name").unwrap_or("TikTok account").to_owned(),
    })
}

/// Interactive sign-in, then read the signed-in user. Refuses a sign-in that did not grant
/// the upload permission (TikTok lets people untick it).
pub async fn connect(
    http: &Client,
    endpoints: &Endpoints,
    client: &OAuthClient,
    credential_id: Uuid,
    browser: &dyn Browser,
    loopback: &LoopbackConfig,
    cancel: CancellationToken,
) -> Result<Connected, AuthError> {
    let tokens = oauth2::authorize(http, &endpoints.provider(), client, browser, loopback, cancel).await?;
    if !granted(&tokens.scope).iter().any(|s| s == "video.upload") {
        return Err(AuthError::Invalid(
            "TikTok did not allow Fanout to upload videos. Connect again and leave every permission ticked.".into(),
        ));
    }
    let user = fetch_user(http, endpoints, &tokens.access).await?;
    Ok(Connected {
        credential_id,
        user,
        tokens,
    })
}

fn rfc3339(t: Option<OffsetDateTime>) -> Option<String> {
    t.and_then(|t| t.format(&Rfc3339).ok())
}

pub fn save(db: &mut Db, secrets: &dyn SecretStore, c: &Connected) -> CoreResult<ConnectedAccount> {
    let new = NewAccount {
        platform: PlatformId::Tiktok,
        credential_id: Some(c.credential_id),
        remote_account_id: c.user.open_id.clone(),
        handle: c.user.display_name.clone(),
        display_name: Some(c.user.display_name.clone()),
        server_url: None,
        scopes_granted: granted(&c.tokens.scope),
        access_expires_at: rfc3339(c.tokens.expires_at),
        refresh_expires_at: None,
    };
    let tokens = AccountTokens {
        access: c.tokens.access.clone(),
        refresh: c.tokens.refresh.clone(),
        dpop_key: None,
        app_password: None,
    };
    accounts::upsert_connected(db, secrets, new, &tokens)
}

fn lock(db: &Mutex<Db>) -> Result<std::sync::MutexGuard<'_, Db>, PublishError> {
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

struct Stored {
    client: OAuthClient,
    access: SecretString,
    refresh: Option<SecretString>,
    expires_at: Option<OffsetDateTime>,
}

fn load(db: &Db, secrets: &dyn SecretStore, id: Uuid) -> CoreResult<Stored> {
    let account = accounts::get(db, id)?;
    let reconnect = || CoreError::NotFound("The TikTok sign-in is missing. Reconnect the account.".into());
    if account.status == AccountStatus::Disconnected || account.platform != PlatformId::Tiktok {
        return Err(reconnect());
    }
    let client = load_client(db, secrets, account.credential_id.ok_or_else(reconnect)?)?;
    Ok(Stored {
        client,
        access: secrets.get(&SecretKey::AccessToken(id))?.ok_or_else(reconnect)?,
        refresh: secrets.get(&SecretKey::RefreshToken(id))?,
        expires_at: account
            .access_expires_at
            .as_deref()
            .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok()),
    })
}

/// An access token valid for at least [`REFRESH_MARGIN`], refreshing (and storing the rotated
/// refresh token) when needed or when `force` is set. A rejected refresh marks the account
/// `needs_reauth`.
pub async fn fresh_access(
    http: &Client,
    endpoints: &Endpoints,
    db: &Mutex<Db>,
    secrets: &dyn SecretStore,
    id: Uuid,
    force: bool,
) -> Result<SecretString, PublishError> {
    let stored = {
        let guard = lock(db)?;
        load(&guard, secrets, id).map_err(|e| match e {
            CoreError::NotFound(_) | CoreError::Invalid(_) => PublishError::NeedsReauth,
            other => PublishError::Transient(other.to_string()),
        })?
    };
    let fresh = stored
        .expires_at
        .is_some_and(|e| e - REFRESH_MARGIN > OffsetDateTime::now_utc());
    if fresh && !force {
        return Ok(stored.access);
    }
    let Some(refresh_token) = stored.refresh else {
        park(db, id);
        return Err(PublishError::NeedsReauth);
    };
    match oauth2::refresh(http, &endpoints.provider(), &stored.client, &refresh_token).await {
        Ok(t) => {
            let tokens = AccountTokens {
                access: t.access.clone(),
                refresh: t.refresh.or(Some(refresh_token)),
                dpop_key: None,
                app_password: None,
            };
            let guard = lock(db)?;
            accounts::store_tokens(&guard, secrets, id, &tokens, rfc3339(t.expires_at))
                .map_err(|e| PublishError::Transient(e.to_string()))?;
            Ok(t.access)
        }
        Err(AuthError::Network(m)) => Err(PublishError::Transient(format!("could not reach {m}"))),
        Err(e) => {
            tracing::info!(error = %e, "TikTok refresh rejected; account needs reconnect");
            park(db, id);
            Err(PublishError::NeedsReauth)
        }
    }
}

/// Best-effort revocation at TikTok, then local removal of every secret.
pub async fn disconnect(
    http: &Client,
    endpoints: &Endpoints,
    db: &Mutex<Db>,
    secrets: &dyn SecretStore,
    id: Uuid,
) -> CoreResult<()> {
    let poisoned = || CoreError::Invalid("the local database is unavailable".into());
    let revocation = {
        let guard = db.lock().map_err(|_| poisoned())?;
        let account = accounts::get(&guard, id)?;
        let client = account.credential_id.and_then(|c| load_client(&guard, secrets, c).ok());
        let token = secrets.get(&SecretKey::AccessToken(id))?;
        client.zip(token)
    };
    if let Some((client, token)) = revocation {
        if let Err(e) = oauth2::revoke_with_client(http, &endpoints.provider(), &client, &token).await {
            tracing::warn!(error = %e, "TikTok token revocation failed; removing local sign-in anyway");
        }
    }
    let mut guard = db.lock().map_err(|_| poisoned())?;
    accounts::disconnect(&mut guard, secrets, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{self, AccountStatus};
    use crate::adapters::PublishError;
    use crate::credentials::{self, NewClientCredential};
    use crate::db::Db;
    use crate::oauth::atproto::AuthError;
    use crate::oauth::browser::testing::CallbackBrowser;
    use crate::oauth::http::client as http_client;
    use crate::oauth::loopback::{CancellationToken, LoopbackConfig};
    use crate::oauth::oauth2::TokenSet;
    use crate::platform::PlatformId;
    use crate::secrets::{MemorySecretStore, SecretKey, SecretStore, SecretString};
    use serde_json::json;
    use std::sync::Mutex;
    use std::time::Duration;
    use time::OffsetDateTime;
    use uuid::Uuid;
    use wiremock::matchers::{body_string_contains, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn new_credential(platform: PlatformId, secret: Option<&str>) -> NewClientCredential {
        NewClientCredential {
            platform,
            client_id: "awclientkey".into(),
            client_secret: secret.map(SecretString::new),
            redirect_mode: None,
            redirect_port: None,
            instance_url: None,
        }
    }

    struct Fx {
        server: MockServer,
        endpoints: Endpoints,
        db: Db,
        secrets: MemorySecretStore,
        credential: Uuid,
    }

    async fn fx() -> Fx {
        let server = MockServer::start().await;
        let endpoints = Endpoints::local(&server.uri());
        let mut db = Db::open_in_memory().unwrap();
        let secrets = MemorySecretStore::new();
        let credential = credentials::create(&mut db, &secrets, new_credential(PlatformId::Tiktok, Some("tsecret")))
            .unwrap()
            .id;
        Fx {
            server,
            endpoints,
            db,
            secrets,
            credential,
        }
    }

    async fn mount_code_exchange(f: &Fx, scope: &str) {
        Mock::given(path("/v2/oauth/token/"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("client_key=awclientkey"))
            .and(body_string_contains("client_secret=tsecret"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "act.first", "refresh_token": "rft.first", "expires_in": 86400,
                "refresh_expires_in": 31536000, "open_id": "o-123", "scope": scope, "token_type": "Bearer"
            })))
            .mount(&f.server)
            .await;
    }

    async fn mount_user(f: &Fx, body: serde_json::Value) {
        Mock::given(method("GET"))
            .and(path("/v2/user/info/"))
            .and(query_param("fields", "open_id,display_name"))
            .and(header("authorization", "Bearer act.first"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&f.server)
            .await;
    }

    fn user_ok() -> serde_json::Value {
        json!({
            "data": {"user": {"open_id": "o-123", "display_name": "Ann Creates"}},
            "error": {"code": "ok", "message": "", "log_id": "l1"}
        })
    }

    async fn do_connect(f: &Fx) -> Result<Connected, AuthError> {
        let client = load_client(&f.db, &f.secrets, f.credential).unwrap();
        let cfg = LoopbackConfig {
            timeout: Duration::from_secs(10),
            ..LoopbackConfig::default()
        };
        connect(
            &http_client(),
            &f.endpoints,
            &client,
            f.credential,
            &CallbackBrowser::new("tcode"),
            &cfg,
            CancellationToken::new(),
        )
        .await
    }

    #[test]
    fn client_must_be_a_tiktok_credential_with_a_secret() {
        let mut db = Db::open_in_memory().unwrap();
        let secrets = MemorySecretStore::new();
        let ok = credentials::create(&mut db, &secrets, new_credential(PlatformId::Tiktok, Some("s"))).unwrap();
        let c = load_client(&db, &secrets, ok.id).unwrap();
        assert_eq!(c.id, "awclientkey");
        assert_eq!(c.secret.unwrap().expose(), "s");
        let yt = credentials::create(&mut db, &secrets, new_credential(PlatformId::Youtube, Some("s"))).unwrap();
        assert!(load_client(&db, &secrets, yt.id).is_err());
        assert!(load_client(&db, &secrets, Uuid::now_v7()).is_err());
    }

    #[test]
    fn the_provider_is_tiktok_desktop_on_a_random_loopback_port() {
        let p = Endpoints::default().provider();
        assert_eq!(p.dialect, crate::oauth::oauth2::Dialect::Tiktok);
        assert_eq!(p.auth_url.as_str(), "https://www.tiktok.com/v2/auth/authorize/");
        assert_eq!(p.token_url.as_str(), "https://open.tiktokapis.com/v2/oauth/token/");
        assert_eq!(p.scopes, vec!["user.info.basic", "video.upload"]);
        assert_eq!(p.redirect_port, crate::oauth::loopback::RedirectPort::Random);
        assert!(!p.allow_insecure);
    }

    #[tokio::test]
    async fn connect_saves_the_tiktok_user_and_keeps_tokens_in_the_keychain() {
        let mut f = fx().await;
        mount_code_exchange(&f, "user.info.basic,video.upload").await;
        mount_user(&f, user_ok()).await;
        let c = do_connect(&f).await.unwrap();
        let acct = save(&mut f.db, &f.secrets, &c).unwrap();
        assert_eq!(acct.platform, PlatformId::Tiktok);
        assert_eq!(acct.remote_account_id, "o-123");
        assert_eq!(acct.handle, "Ann Creates");
        assert_eq!(acct.display_name.as_deref(), Some("Ann Creates"));
        assert_eq!(acct.credential_id, Some(f.credential));
        assert_eq!(acct.scopes_granted, vec!["user.info.basic", "video.upload"]);
        assert_eq!(
            f.secrets
                .get(&SecretKey::AccessToken(acct.id))
                .unwrap()
                .unwrap()
                .expose(),
            "act.first"
        );
        assert_eq!(
            f.secrets
                .get(&SecretKey::RefreshToken(acct.id))
                .unwrap()
                .unwrap()
                .expose(),
            "rft.first"
        );
    }

    #[tokio::test]
    async fn connecting_without_the_upload_permission_is_refused() {
        let f = fx().await;
        mount_code_exchange(&f, "user.info.basic").await;
        mount_user(&f, user_ok()).await;
        match do_connect(&f).await {
            Err(AuthError::Invalid(m)) => assert!(m.contains("upload"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn a_user_lookup_error_is_reported() {
        let f = fx().await;
        mount_code_exchange(&f, "user.info.basic,video.upload").await;
        mount_user(
            &f,
            json!({"data": {}, "error": {"code": "access_token_invalid", "message": "bad", "log_id": "l2"}}),
        )
        .await;
        assert!(matches!(do_connect(&f).await, Err(AuthError::Protocol(_))));
    }

    async fn connected(f: &mut Fx, expires_in: i64) -> Uuid {
        let c = Connected {
            credential_id: f.credential,
            user: User {
                open_id: "o-1".into(),
                display_name: "Ann".into(),
            },
            tokens: TokenSet {
                access: SecretString::new("act.old"),
                refresh: Some(SecretString::new("rft.old")),
                expires_at: Some(OffsetDateTime::now_utc() + time::Duration::seconds(expires_in)),
                scope: "user.info.basic,video.upload".into(),
            },
        };
        save(&mut f.db, &f.secrets, &c).unwrap().id
    }

    #[tokio::test]
    async fn a_fresh_token_is_used_as_is() {
        let mut f = fx().await;
        let id = connected(&mut f, 3600).await;
        let db = Mutex::new(f.db);
        let t = fresh_access(&http_client(), &f.endpoints, &db, &f.secrets, id, false)
            .await
            .unwrap();
        assert_eq!(t.expose(), "act.old");
        assert!(f.server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_expiring_token_is_refreshed_and_the_rotated_refresh_token_saved() {
        let mut f = fx().await;
        let id = connected(&mut f, 60).await;
        Mock::given(path("/v2/oauth/token/"))
            .and(body_string_contains("grant_type=refresh_token"))
            .and(body_string_contains("refresh_token=rft.old"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "act.new", "refresh_token": "rft.new", "expires_in": 86400
            })))
            .expect(1)
            .mount(&f.server)
            .await;
        let db = Mutex::new(f.db);
        let t = fresh_access(&http_client(), &f.endpoints, &db, &f.secrets, id, false)
            .await
            .unwrap();
        assert_eq!(t.expose(), "act.new");
        assert_eq!(
            f.secrets.get(&SecretKey::RefreshToken(id)).unwrap().unwrap().expose(),
            "rft.new"
        );
    }

    #[tokio::test]
    async fn a_revoked_grant_parks_the_account() {
        let mut f = fx().await;
        let id = connected(&mut f, 3600).await;
        Mock::given(path("/v2/oauth/token/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"error": "invalid_grant"})))
            .mount(&f.server)
            .await;
        let db = Mutex::new(f.db);
        let r = fresh_access(&http_client(), &f.endpoints, &db, &f.secrets, id, true).await;
        assert_eq!(r.unwrap_err(), PublishError::NeedsReauth);
        assert_eq!(
            accounts::get(&db.lock().unwrap(), id).unwrap().status,
            AccountStatus::NeedsReauth
        );
    }

    #[tokio::test]
    async fn disconnect_revokes_with_the_client_and_removes_secrets_even_if_revocation_fails() {
        let mut f = fx().await;
        let id = connected(&mut f, 3600).await;
        Mock::given(path("/v2/oauth/revoke/"))
            .and(body_string_contains("client_key=awclientkey"))
            .and(body_string_contains("token=act.old"))
            .respond_with(ResponseTemplate::new(503))
            .expect(1)
            .mount(&f.server)
            .await;
        let db = Mutex::new(f.db);
        disconnect(&http_client(), &f.endpoints, &db, &f.secrets, id)
            .await
            .unwrap();
        assert!(f.secrets.get(&SecretKey::AccessToken(id)).unwrap().is_none());
        assert!(f.secrets.get(&SecretKey::RefreshToken(id)).unwrap().is_none());
        assert_eq!(
            accounts::get(&db.lock().unwrap(), id).unwrap().status,
            AccountStatus::Disconnected
        );
    }
}
