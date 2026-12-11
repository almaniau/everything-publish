//! Meta sign-in with the user's own Meta app: Facebook Login (PKCE, fixed `localhost` port),
//! a long-lived user token, then one account per granted Page and per linked Instagram
//! Business/Creator account. Page tokens from a long-lived user token do not expire.
//!
//! Keychain only: a Page or Instagram account's `acct:<id>:access` is its Page token, and
//! `acct:<id>:refresh` is the long-lived user token, kept only to revoke on disconnect.

use std::sync::Mutex;

use reqwest::Client;
use time::OffsetDateTime;
use uuid::Uuid;

use serde_json::Value;
use time::format_description::well_known::Rfc3339;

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
use crate::oauth::oauth2::{self, OAuthClient};
use crate::platform::PlatformId;
use crate::secrets::{SecretKey, SecretStore, SecretString};

#[derive(Debug, Clone)]
pub struct InstagramAccount {
    pub id: String,
    pub username: String,
}

#[derive(Debug, Clone)]
pub struct Page {
    pub id: String,
    pub name: String,
    pub token: SecretString,
    pub instagram: Option<InstagramAccount>,
}

#[derive(Debug)]
pub struct Connected {
    pub credential_id: Uuid,
    pub user_token: SecretString,
    pub user_expires_at: Option<OffsetDateTime>,
    pub pages: Vec<Page>,
}

/// The user's Meta app for `credential_id` and its redirect port. Must be the Meta (Facebook
/// Page) credential, with its App Secret.
pub fn load_client(db: &Db, secrets: &dyn SecretStore, credential_id: Uuid) -> CoreResult<(OAuthClient, u16)> {
    let cred = credentials::get(db, credential_id)?;
    if cred.platform != PlatformId::FacebookPage {
        return Err(CoreError::Invalid("That client is not a Meta (Facebook) app.".into()));
    }
    let secret = credentials::read_secret(db, secrets, credential_id)?
        .ok_or_else(|| CoreError::Invalid("The Meta App Secret is missing. Add it in Settings.".into()))?;
    Ok((
        OAuthClient {
            id: cred.client_id,
            secret: Some(secret),
        },
        cred.redirect_port.unwrap_or(super::DEFAULT_REDIRECT_PORT),
    ))
}

fn network(url: &url::Url) -> AuthError {
    AuthError::Network(url.host_str().unwrap_or("graph.facebook.com").to_owned())
}

/// Trade a short-lived user token for a long-lived one (about 60 days).
async fn long_lived(
    http: &Client,
    endpoints: &Endpoints,
    client: &OAuthClient,
    short: &SecretString,
) -> Result<(SecretString, Option<OffsetDateTime>), AuthError> {
    let url = endpoints
        .graph_url("oauth/access_token")
        .map_err(|e| AuthError::Invalid(e.to_string()))?;
    let secret = client.secret.as_ref().map(SecretString::expose).unwrap_or_default();
    let resp = http
        .post(url.clone())
        .form(&[
            ("grant_type", "fb_exchange_token"),
            ("client_id", client.id.as_str()),
            ("client_secret", secret),
            ("fb_exchange_token", short.expose()),
        ])
        .send()
        .await
        .map_err(|_| network(&url))?;
    let status = resp.status();
    let body = read_json(resp).await?;
    let token = body
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty());
    match token {
        Some(t) if status.is_success() => Ok((
            SecretString::new(t),
            body.get("expires_in")
                .and_then(Value::as_i64)
                .map(|secs| OffsetDateTime::now_utc() + time::Duration::seconds(secs)),
        )),
        _ => Err(AuthError::Protocol(format!(
            "long-lived token exchange returned {status}"
        ))),
    }
}

/// Pages the user granted, with their Page tokens and linked Instagram accounts.
async fn pages(http: &Client, endpoints: &Endpoints, user: &SecretString) -> Result<Vec<Page>, AuthError> {
    let mut url = endpoints
        .graph_url("me/accounts")
        .map_err(|e| AuthError::Invalid(e.to_string()))?;
    url.query_pairs_mut()
        .append_pair("fields", "id,name,access_token,instagram_business_account{id,username}")
        .append_pair("limit", "100");
    let resp = http
        .get(url.clone())
        .bearer_auth(user.expose())
        .header("accept", "application/json")
        .send()
        .await
        .map_err(|_| network(&url))?;
    let status = resp.status();
    let body = read_json(resp).await?;
    if !status.is_success() {
        return Err(AuthError::Protocol(format!("Page lookup returned {status}")));
    }
    let text = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let found: Vec<Page> = body
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some(Page {
                id: text(p, "id")?,
                name: text(p, "name").unwrap_or_else(|| "Facebook Page".into()),
                token: SecretString::new(text(p, "access_token")?),
                instagram: p.get("instagram_business_account").and_then(|ig| {
                    Some(InstagramAccount {
                        id: text(ig, "id")?,
                        username: text(ig, "username").unwrap_or_else(|| "instagram".into()),
                    })
                }),
            })
        })
        .collect();
    if found.is_empty() {
        return Err(AuthError::Invalid(
            "Grant Fanout access to at least one Facebook Page you manage, then connect again. Instagram connects through the Page it is linked to.".into(),
        ));
    }
    Ok(found)
}

/// Interactive sign-in, long-lived token exchange, and Page and Instagram discovery.
#[allow(clippy::too_many_arguments)]
pub async fn connect(
    http: &Client,
    endpoints: &Endpoints,
    client: &OAuthClient,
    credential_id: Uuid,
    port: u16,
    browser: &dyn Browser,
    loopback: &LoopbackConfig,
    cancel: CancellationToken,
) -> Result<Connected, AuthError> {
    let short = oauth2::authorize(http, &endpoints.provider(port), client, browser, loopback, cancel).await?;
    let (user_token, user_expires_at) = long_lived(http, endpoints, client, &short.access).await?;
    let pages = pages(http, endpoints, &user_token).await?;
    Ok(Connected {
        credential_id,
        user_token,
        user_expires_at,
        pages,
    })
}

fn rfc3339(t: Option<OffsetDateTime>) -> Option<String> {
    t.and_then(|t| t.format(&Rfc3339).ok())
}

/// One account per Page and per linked Instagram account, all sharing the Meta credential.
pub fn save(db: &mut Db, secrets: &dyn SecretStore, c: &Connected) -> CoreResult<Vec<ConnectedAccount>> {
    let scopes: Vec<String> = super::SCOPES.iter().map(|s| (*s).to_owned()).collect();
    let mut saved = Vec::new();
    for page in &c.pages {
        let tokens = AccountTokens {
            access: page.token.clone(),
            refresh: Some(c.user_token.clone()),
            dpop_key: None,
            app_password: None,
        };
        let account = |platform, remote: &str, handle: &str| NewAccount {
            platform,
            credential_id: Some(c.credential_id),
            remote_account_id: remote.to_owned(),
            handle: handle.to_owned(),
            display_name: Some(page.name.clone()),
            server_url: None,
            scopes_granted: scopes.clone(),
            access_expires_at: None,
            refresh_expires_at: rfc3339(c.user_expires_at),
        };
        saved.push(accounts::upsert_connected(
            db,
            secrets,
            account(PlatformId::FacebookPage, &page.id, &page.name),
            &tokens,
        )?);
        if let Some(ig) = &page.instagram {
            saved.push(accounts::upsert_connected(
                db,
                secrets,
                account(PlatformId::Instagram, &ig.id, &ig.username),
                &tokens,
            )?);
        }
    }
    Ok(saved)
}

/// The Page token used to publish for a Page or Instagram account.
pub fn access(db: &Mutex<Db>, secrets: &dyn SecretStore, id: Uuid) -> Result<SecretString, PublishError> {
    let db = db
        .lock()
        .map_err(|_| PublishError::Transient("the local database is unavailable".into()))?;
    let active = accounts::get(&db, id).is_ok_and(|a| a.status != AccountStatus::Disconnected);
    if !active {
        return Err(PublishError::NeedsReauth);
    }
    secrets
        .get(&SecretKey::AccessToken(id))
        .map_err(|e| PublishError::Transient(e.to_string()))?
        .ok_or(PublishError::NeedsReauth)
}

/// Delete the account. When it is the last active account on this Meta app, also revoke the
/// app's permissions at Meta (best effort).
pub async fn disconnect(
    http: &Client,
    endpoints: &Endpoints,
    db: &Mutex<Db>,
    secrets: &dyn SecretStore,
    id: Uuid,
) -> CoreResult<()> {
    let poisoned = || CoreError::Invalid("the local database is unavailable".into());
    let user_token = {
        let guard = db.lock().map_err(|_| poisoned())?;
        let account = accounts::get(&guard, id)?;
        let others = accounts::list_active(&guard)?
            .into_iter()
            .any(|a| a.id != id && a.credential_id.is_some() && a.credential_id == account.credential_id);
        if others {
            None
        } else {
            secrets.get(&SecretKey::RefreshToken(id))?
        }
    };
    if let Some(token) = user_token {
        if let Err(e) = revoke(http, endpoints, &token).await {
            tracing::warn!(error = %e, "Meta permission revocation failed; removing local sign-in anyway");
        }
    }
    let mut guard = db.lock().map_err(|_| poisoned())?;
    accounts::disconnect(&mut guard, secrets, id)
}

async fn revoke(http: &Client, endpoints: &Endpoints, user: &SecretString) -> Result<(), PublishError> {
    let url = endpoints.graph_url("me/permissions")?;
    let resp = http
        .delete(url)
        .bearer_auth(user.expose())
        .send()
        .await
        .map_err(|e| PublishError::Transient(e.without_url().to_string()))?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(PublishError::Transient(format!(
            "revocation returned {}",
            resp.status()
        )))
    }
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
    use wiremock::matchers::{body_string_contains, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn new_credential(platform: PlatformId, port: Option<u16>, secret: Option<&str>) -> NewClientCredential {
        NewClientCredential {
            platform,
            client_id: "1234567890".into(),
            client_secret: secret.map(SecretString::new),
            redirect_mode: None,
            redirect_port: port,
            instance_url: None,
        }
    }

    struct Fx {
        server: MockServer,
        endpoints: Endpoints,
        db: Db,
        secrets: MemorySecretStore,
        credential: Uuid,
        port: u16,
    }

    async fn fx() -> Fx {
        let server = MockServer::start().await;
        let endpoints = Endpoints::local(&server.uri());
        let mut db = Db::open_in_memory().unwrap();
        let secrets = MemorySecretStore::new();
        let port = free_port();
        let credential = credentials::create(
            &mut db,
            &secrets,
            new_credential(PlatformId::FacebookPage, Some(port), Some("msecret")),
        )
        .unwrap()
        .id;
        Fx {
            server,
            endpoints,
            db,
            secrets,
            credential,
            port,
        }
    }

    async fn mount_tokens(f: &Fx) {
        Mock::given(method("POST"))
            .and(path("/graph/oauth/access_token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("code_verifier="))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "short-user", "token_type": "bearer", "expires_in": 3600
            })))
            .mount(&f.server)
            .await;
        Mock::given(method("POST"))
            .and(path("/graph/oauth/access_token"))
            .and(body_string_contains("grant_type=fb_exchange_token"))
            .and(body_string_contains("fb_exchange_token=short-user"))
            .and(body_string_contains("client_secret=msecret"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "long-user", "token_type": "bearer", "expires_in": 5_183_944
            })))
            .mount(&f.server)
            .await;
    }

    async fn mount_pages(f: &Fx, data: serde_json::Value) {
        Mock::given(method("GET"))
            .and(path("/graph/me/accounts"))
            .and(header("authorization", "Bearer long-user"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": data })))
            .mount(&f.server)
            .await;
    }

    fn two_pages() -> serde_json::Value {
        json!([
            {"id": "P1", "name": "My Page", "access_token": "page-1",
             "instagram_business_account": {"id": "IG1", "username": "me.reels"}},
            {"id": "P2", "name": "Other Page", "access_token": "page-2"}
        ])
    }

    async fn do_connect(f: &Fx) -> (Result<Connected, AuthError>, CallbackBrowser) {
        let (client, port) = load_client(&f.db, &f.secrets, f.credential).unwrap();
        let browser = CallbackBrowser::new("mcode");
        let cfg = LoopbackConfig {
            timeout: Duration::from_secs(10),
            ..LoopbackConfig::default()
        };
        let r = connect(
            &http_client(),
            &f.endpoints,
            &client,
            f.credential,
            port,
            &browser,
            &cfg,
            CancellationToken::new(),
        )
        .await;
        (r, browser)
    }

    #[test]
    fn load_client_needs_the_meta_credential_with_its_secret() {
        let mut db = Db::open_in_memory().unwrap();
        let secrets = MemorySecretStore::new();
        let meta = credentials::create(
            &mut db,
            &secrets,
            new_credential(PlatformId::FacebookPage, Some(53682), Some("s")),
        )
        .unwrap();
        let (client, port) = load_client(&db, &secrets, meta.id).unwrap();
        assert_eq!(client.id, "1234567890");
        assert_eq!(client.secret.unwrap().expose(), "s");
        assert_eq!(port, 53682);
        let yt = credentials::create(&mut db, &secrets, new_credential(PlatformId::Youtube, None, Some("s"))).unwrap();
        assert!(load_client(&db, &secrets, yt.id).is_err());
        assert!(load_client(&db, &secrets, Uuid::now_v7()).is_err());
    }

    #[tokio::test]
    async fn connect_trades_for_a_long_lived_token_and_finds_pages_and_instagram() {
        let f = fx().await;
        mount_tokens(&f).await;
        mount_pages(&f, two_pages()).await;
        let (r, browser) = do_connect(&f).await;
        let c = r.unwrap();
        assert_eq!(c.user_token.expose(), "long-user");
        assert!(c.user_expires_at.is_some());
        assert_eq!(c.pages.len(), 2);
        assert_eq!(c.pages[0].token.expose(), "page-1");
        assert_eq!(c.pages[0].instagram.as_ref().unwrap().username, "me.reels");
        assert!(c.pages[1].instagram.is_none());
        let opened = browser.opened.lock().unwrap();
        let q: std::collections::HashMap<_, _> = opened[0].query_pairs().into_owned().collect();
        assert_eq!(q["redirect_uri"], format!("http://localhost:{}/callback", f.port));
        assert_eq!(q["code_challenge_method"], "S256");
    }

    #[tokio::test]
    async fn no_granted_page_is_an_actionable_error() {
        let f = fx().await;
        mount_tokens(&f).await;
        mount_pages(&f, json!([])).await;
        match do_connect(&f).await.0 {
            Err(AuthError::Invalid(m)) => assert!(m.contains("Page"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    async fn connected(f: &mut Fx) -> Vec<ConnectedAccount> {
        mount_tokens(f).await;
        mount_pages(f, two_pages()).await;
        let c = do_connect(f).await.0.unwrap();
        save(&mut f.db, &f.secrets, &c).unwrap()
    }

    #[tokio::test]
    async fn save_creates_page_and_instagram_accounts_on_one_credential() {
        let mut f = fx().await;
        let saved = connected(&mut f).await;
        let find = |p: PlatformId, remote: &str| {
            saved
                .iter()
                .find(|a| a.platform == p && a.remote_account_id == remote)
                .unwrap()
                .clone()
        };
        let (p1, p2, ig) = (
            find(PlatformId::FacebookPage, "P1"),
            find(PlatformId::FacebookPage, "P2"),
            find(PlatformId::Instagram, "IG1"),
        );
        assert_eq!(saved.len(), 3);
        assert_eq!(p1.handle, "My Page");
        assert_eq!(ig.handle, "me.reels");
        assert_eq!(ig.display_name.as_deref(), Some("My Page"));
        assert!(saved.iter().all(|a| a.credential_id == Some(f.credential)));
        let get = |k| f.secrets.get(&k).unwrap().unwrap().expose().to_owned();
        assert_eq!(get(SecretKey::AccessToken(p1.id)), "page-1");
        assert_eq!(get(SecretKey::AccessToken(ig.id)), "page-1");
        assert_eq!(get(SecretKey::AccessToken(p2.id)), "page-2");
        assert_eq!(get(SecretKey::RefreshToken(ig.id)), "long-user");
        let rows: Vec<String> = {
            let mut stmt = f.db.conn().prepare("SELECT * FROM connected_account").unwrap();
            let n = stmt.column_count();
            stmt.query_map([], |r| {
                Ok((0..n)
                    .map(|i| {
                        r.get::<_, rusqlite::types::Value>(i)
                            .map(|v| format!("{v:?}"))
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
        };
        for row in rows {
            assert!(!row.contains("page-1") && !row.contains("long-user"), "{row}");
        }
    }

    #[tokio::test]
    async fn access_reads_the_page_token_or_asks_to_reconnect() {
        let mut f = fx().await;
        let saved = connected(&mut f).await;
        let ig = saved.iter().find(|a| a.platform == PlatformId::Instagram).unwrap().id;
        let secrets = std::mem::take(&mut f.secrets);
        let db = Mutex::new(std::mem::replace(&mut f.db, Db::open_in_memory().unwrap()));
        assert_eq!(access(&db, &secrets, ig).unwrap().expose(), "page-1");
        secrets.delete(&SecretKey::AccessToken(ig)).unwrap();
        assert_eq!(access(&db, &secrets, ig).unwrap_err(), PublishError::NeedsReauth);
        assert_eq!(
            access(&db, &secrets, Uuid::now_v7()).unwrap_err(),
            PublishError::NeedsReauth
        );
    }

    #[tokio::test]
    async fn disconnect_revokes_only_when_the_last_meta_account_goes() {
        let mut f = fx().await;
        let saved = connected(&mut f).await;
        Mock::given(method("DELETE"))
            .and(path("/graph/me/permissions"))
            .and(header("authorization", "Bearer long-user"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"success": true})))
            .expect(1)
            .mount(&f.server)
            .await;
        let secrets = std::mem::take(&mut f.secrets);
        let db = Mutex::new(std::mem::replace(&mut f.db, Db::open_in_memory().unwrap()));
        for a in &saved {
            disconnect(&http_client(), &f.endpoints, &db, &secrets, a.id)
                .await
                .unwrap();
        }
        assert!(accounts::list_active(&db.lock().unwrap()).unwrap().is_empty());
        assert_eq!(secrets.len(), 1, "only the Meta app secret remains");
    }
}
