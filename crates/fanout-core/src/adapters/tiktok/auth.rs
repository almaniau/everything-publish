//! TikTok sign-in (Login Kit for Desktop), user lookup, token refresh, and disconnect.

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
            f.secrets.get(&SecretKey::AccessToken(acct.id)).unwrap().unwrap().expose(),
            "act.first"
        );
        assert_eq!(
            f.secrets.get(&SecretKey::RefreshToken(acct.id)).unwrap().unwrap().expose(),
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
