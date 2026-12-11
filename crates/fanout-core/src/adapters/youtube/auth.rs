//! YouTube sign-in with the user's Google OAuth client, channel lookup, token refresh, and
//! disconnect. Tokens live only in the keychain (`acct:<id>:access`, `acct:<id>:refresh`).

use std::sync::Mutex;

use reqwest::Client;
use time::OffsetDateTime;
use uuid::Uuid;

use super::Endpoints;
use crate::accounts::{self, AccountTokens, ConnectedAccount};
use crate::adapters::PublishError;
use crate::db::Db;
use crate::error::CoreResult;
use crate::oauth::atproto::AuthError;
use crate::oauth::browser::Browser;
use crate::oauth::loopback::{CancellationToken, LoopbackConfig};
use crate::oauth::oauth2::{OAuthClient, TokenSet};
use crate::secrets::{SecretStore, SecretString};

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
    let _ = (db, secrets, credential_id);
    todo!("load_client")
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
    let _ = (http, endpoints, client, credential_id, browser, loopback, cancel);
    todo!("connect")
}

pub fn save(db: &mut Db, secrets: &dyn SecretStore, c: &Connected) -> CoreResult<ConnectedAccount> {
    let _ = (db, secrets, c, AccountTokens::clone);
    todo!("save")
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
    let _ = (http, endpoints, db, secrets, id, force, OffsetDateTime::now_utc);
    todo!("fresh_access")
}

/// Best-effort revocation at Google, then local removal of every secret.
pub async fn disconnect(
    http: &Client,
    endpoints: &Endpoints,
    db: &Mutex<Db>,
    secrets: &dyn SecretStore,
    id: Uuid,
) -> CoreResult<()> {
    let _ = (http, endpoints, db, secrets, id);
    todo!("disconnect")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::AccountStatus;
    use crate::credentials::{self, NewClientCredential};
    use crate::oauth::browser::testing::CallbackBrowser;
    use crate::oauth::http::client as http_client;
    use crate::platform::PlatformId;
    use crate::secrets::{MemorySecretStore, SecretKey};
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
