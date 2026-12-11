//! YouTube sign-in with the user's Google OAuth client, channel lookup, token refresh, and
//! disconnect. Tokens live only in the keychain (`acct:<id>:access`, `acct:<id>:refresh`).

use std::sync::Mutex;

use reqwest::Client;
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
use time::format_description::well_known::Rfc3339;

/// Refresh when the access token has less than this left.
pub const REFRESH_MARGIN: time::Duration = time::Duration::minutes(5);

#[derive(Debug, Clone)]
pub struct Channel {
    pub id: String,
    pub title: String,
    /// `@handle` when the channel has one.
    pub handle: Option<String>,
}

#[derive(Debug)]
pub struct Connected {
    pub credential_id: Uuid,
    pub channel: Channel,
    pub tokens: TokenSet,
}

/// The user's Google client for `credential_id`: must be a YouTube credential with a secret.
pub fn load_client(db: &Db, secrets: &dyn SecretStore, credential_id: Uuid) -> CoreResult<OAuthClient> {
    let cred = credentials::get(db, credential_id)?;
    if cred.platform != PlatformId::Youtube {
        return Err(CoreError::Invalid(
            "That client is not a YouTube (Google) client.".into(),
        ));
    }
    let secret = credentials::read_secret(db, secrets, credential_id)?
        .ok_or_else(|| CoreError::Invalid("The Google client secret is missing. Add it in Settings.".into()))?;
    Ok(OAuthClient {
        id: cred.client_id,
        secret: Some(secret),
    })
}

async fn fetch_channel(http: &Client, endpoints: &Endpoints, access: &SecretString) -> Result<Channel, AuthError> {
    let mut url = endpoints.api.clone();
    url.path_segments_mut()
        .map_err(|()| AuthError::Invalid("bad YouTube API address".into()))?
        .push("channels");
    url.query_pairs_mut()
        .append_pair("part", "snippet")
        .append_pair("mine", "true");
    let resp = http
        .get(url)
        .bearer_auth(access.expose())
        .header("accept", "application/json")
        .send()
        .await
        .map_err(|_| AuthError::Network("www.googleapis.com".into()))?;
    let status = resp.status();
    let body = read_json(resp).await?;
    if !status.is_success() {
        return Err(AuthError::Protocol(format!("channel lookup returned {status}")));
    }
    let item = body.pointer("/items/0").ok_or_else(|| {
        AuthError::Invalid(
            "This Google account has no YouTube channel. Create one on youtube.com, then connect again.".into(),
        )
    })?;
    let text = |p: &str| item.pointer(p).and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let id = text("/id").ok_or_else(|| AuthError::Protocol("channel without an id".into()))?;
    Ok(Channel {
        id: id.to_owned(),
        title: text("/snippet/title").unwrap_or(id).to_owned(),
        handle: text("/snippet/customUrl").map(str::to_owned),
    })
}

/// Interactive sign-in, then read the signed-in user's channel.
#[allow(clippy::too_many_arguments)]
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
    let channel = fetch_channel(http, endpoints, &tokens.access).await?;
    Ok(Connected {
        credential_id,
        channel,
        tokens,
    })
}

fn rfc3339(t: Option<OffsetDateTime>) -> Option<String> {
    t.and_then(|t| t.format(&Rfc3339).ok())
}

pub fn save(db: &mut Db, secrets: &dyn SecretStore, c: &Connected) -> CoreResult<ConnectedAccount> {
    let new = NewAccount {
        platform: PlatformId::Youtube,
        credential_id: Some(c.credential_id),
        remote_account_id: c.channel.id.clone(),
        handle: c.channel.handle.clone().unwrap_or_else(|| c.channel.title.clone()),
        display_name: Some(c.channel.title.clone()),
        server_url: None,
        scopes_granted: c.tokens.scope.split_whitespace().map(str::to_owned).collect(),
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
    let reconnect = || CoreError::NotFound("The YouTube sign-in is missing. Reconnect the account.".into());
    if account.status == AccountStatus::Disconnected || account.platform != PlatformId::Youtube {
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

/// An access token valid for at least [`REFRESH_MARGIN`], refreshing (and storing) when
/// needed or when `force` is set. A rejected refresh marks the account `needs_reauth`.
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
                // Google usually omits a new refresh token; keep the one we have.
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
            tracing::info!(error = %e, "Google refresh rejected; account needs reconnect");
            park(db, id);
            Err(PublishError::NeedsReauth)
        }
    }
}

/// Best-effort revocation at Google, then local removal of every secret.
pub async fn disconnect(
    http: &Client,
    endpoints: &Endpoints,
    db: &Mutex<Db>,
    secrets: &dyn SecretStore,
    id: Uuid,
) -> CoreResult<()> {
    let poisoned = || CoreError::Invalid("the local database is unavailable".into());
    let token = {
        let guard = db.lock().map_err(|_| poisoned())?;
        accounts::get(&guard, id)?;
        match secrets.get(&SecretKey::RefreshToken(id))? {
            Some(t) => Some(t),
            None => secrets.get(&SecretKey::AccessToken(id))?,
        }
    };
    if let Some(token) = token {
        if let Err(e) = oauth2::revoke(http, &endpoints.provider(), &token).await {
            tracing::warn!(error = %e, "Google token revocation failed; removing local sign-in anyway");
        }
    }
    let mut guard = db.lock().map_err(|_| poisoned())?;
    accounts::disconnect(&mut guard, secrets, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::{self, NewClientCredential};
    use crate::oauth::browser::testing::CallbackBrowser;
    use crate::oauth::http::client as http_client;
    use crate::secrets::MemorySecretStore;
    use serde_json::json;
    use std::time::Duration;
    use wiremock::matchers::{body_string_contains, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn new_credential(platform: PlatformId, secret: Option<&str>) -> NewClientCredential {
        NewClientCredential {
            platform,
            client_id: "123.apps.googleusercontent.com".into(),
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
        let credential = credentials::create(&mut db, &secrets, new_credential(PlatformId::Youtube, Some("gsecret")))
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

    async fn mount_channel(f: &Fx, items: serde_json::Value) {
        Mock::given(method("GET"))
            .and(path("/youtube/v3/channels"))
            .and(query_param("mine", "true"))
            .and(header("authorization", "Bearer ya29.first"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "items": items })))
            .mount(&f.server)
            .await;
    }

    async fn mount_code_exchange(f: &Fx) {
        Mock::given(path("/token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("client_secret=gsecret"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "ya29.first", "refresh_token": "1//first", "expires_in": 3599,
                "scope": "https://www.googleapis.com/auth/youtube.upload"
            })))
            .mount(&f.server)
            .await;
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
            &CallbackBrowser::new("gcode"),
            &cfg,
            CancellationToken::new(),
        )
        .await
    }

    #[test]
    fn client_must_be_a_youtube_credential_with_a_secret() {
        let mut db = Db::open_in_memory().unwrap();
        let secrets = MemorySecretStore::new();
        let ok = credentials::create(&mut db, &secrets, new_credential(PlatformId::Youtube, Some("s"))).unwrap();
        let c = load_client(&db, &secrets, ok.id).unwrap();
        assert_eq!(c.id, "123.apps.googleusercontent.com");
        assert_eq!(c.secret.unwrap().expose(), "s");
        let tiktok = credentials::create(&mut db, &secrets, new_credential(PlatformId::Tiktok, Some("s"))).unwrap();
        assert!(load_client(&db, &secrets, tiktok.id).is_err());
        assert!(load_client(&db, &secrets, Uuid::now_v7()).is_err());
    }

    #[tokio::test]
    async fn connect_saves_the_channel_and_keeps_tokens_in_the_keychain() {
        let mut f = fx().await;
        mount_code_exchange(&f).await;
        mount_channel(
            &f,
            json!([{"id": "UC123", "snippet": {"title": "My Channel", "customUrl": "@mychannel"}}]),
        )
        .await;
        let c = do_connect(&f).await.unwrap();
        assert_eq!(c.channel.id, "UC123");
        let acct = save(&mut f.db, &f.secrets, &c).unwrap();
        assert_eq!(acct.platform, PlatformId::Youtube);
        assert_eq!(acct.handle, "@mychannel");
        assert_eq!(acct.display_name.as_deref(), Some("My Channel"));
        assert_eq!(acct.credential_id, Some(f.credential));
        assert!(acct.access_expires_at.is_some());
        let access = f.secrets.get(&SecretKey::AccessToken(acct.id)).unwrap().unwrap();
        assert_eq!(access.expose(), "ya29.first");
        assert!(f.secrets.get(&SecretKey::RefreshToken(acct.id)).unwrap().is_some());
    }

    #[tokio::test]
    async fn a_google_account_without_a_channel_cannot_connect() {
        let f = fx().await;
        mount_code_exchange(&f).await;
        mount_channel(&f, json!([])).await;
        match do_connect(&f).await {
            Err(AuthError::Invalid(m)) => assert!(m.contains("no YouTube channel"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    async fn connected(f: &mut Fx, expires_in: i64) -> Uuid {
        let c = Connected {
            credential_id: f.credential,
            channel: Channel {
                id: "UC1".into(),
                title: "Chan".into(),
                handle: None,
            },
            tokens: TokenSet {
                access: SecretString::new("ya29.old"),
                refresh: Some(SecretString::new("1//keep")),
                expires_at: Some(OffsetDateTime::now_utc() + time::Duration::seconds(expires_in)),
                scope: String::new(),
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
        assert_eq!(t.expose(), "ya29.old");
        assert!(f.server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_expiring_token_is_refreshed_and_the_old_refresh_token_kept() {
        let mut f = fx().await;
        let id = connected(&mut f, 60).await;
        Mock::given(path("/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .and(body_string_contains("refresh_token=1%2F%2Fkeep"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"access_token": "ya29.new", "expires_in": 3599})),
            )
            .expect(1)
            .mount(&f.server)
            .await;
        let db = Mutex::new(f.db);
        let t = fresh_access(&http_client(), &f.endpoints, &db, &f.secrets, id, false)
            .await
            .unwrap();
        assert_eq!(t.expose(), "ya29.new");
        assert_eq!(
            f.secrets.get(&SecretKey::RefreshToken(id)).unwrap().unwrap().expose(),
            "1//keep"
        );
        assert_eq!(
            f.secrets.get(&SecretKey::AccessToken(id)).unwrap().unwrap().expose(),
            "ya29.new"
        );
    }

    #[tokio::test]
    async fn a_revoked_grant_parks_the_account() {
        let mut f = fx().await;
        let id = connected(&mut f, 3600).await;
        Mock::given(path("/token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})))
            .mount(&f.server)
            .await;
        let db = Mutex::new(f.db);
        let r = fresh_access(&http_client(), &f.endpoints, &db, &f.secrets, id, true).await;
        assert_eq!(r.unwrap_err(), PublishError::NeedsReauth);
        let status = accounts::get(&db.lock().unwrap(), id).unwrap().status;
        assert_eq!(status, AccountStatus::NeedsReauth);
    }

    #[tokio::test]
    async fn disconnect_revokes_and_removes_secrets_even_if_revocation_fails() {
        let mut f = fx().await;
        let id = connected(&mut f, 3600).await;
        Mock::given(path("/revoke"))
            .and(body_string_contains("token=1%2F%2Fkeep"))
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
        let status = accounts::get(&db.lock().unwrap(), id).unwrap().status;
        assert_eq!(status, AccountStatus::Disconnected);
    }
}
