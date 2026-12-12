//! Connected platform accounts. Tokens go to the keychain; the row keeps only
//! identity, expiry times, and a `token_ref` prefix.

use crate::credentials;
use crate::db::{parse_col, parse_opt_col, Db};
use crate::ids::{new_id, now_rfc3339};
use crate::platform::PlatformId;
use crate::secrets::{SecretKey, SecretStore, SecretString};
use crate::{CoreError, CoreResult};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use uuid::Uuid;

const SELECT: &str = "SELECT id, platform, credential_id, remote_account_id, handle, display_name, server_url, scopes_granted, access_expires_at, refresh_expires_at, status, created_at, updated_at FROM connected_account";

fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ConnectedAccount> {
    let scopes: String = r.get(7)?;
    Ok(ConnectedAccount {
        id: parse_col(r, 0)?,
        platform: parse_col(r, 1)?,
        credential_id: parse_opt_col(r, 2)?,
        remote_account_id: r.get(3)?,
        handle: r.get(4)?,
        display_name: r.get(5)?,
        server_url: r.get(6)?,
        scopes_granted: scopes.split_whitespace().map(str::to_owned).collect(),
        access_expires_at: r.get(8)?,
        refresh_expires_at: r.get(9)?,
        status: parse_col(r, 10)?,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
    })
}

fn write_tokens(secrets: &dyn SecretStore, id: Uuid, tokens: &AccountTokens) -> CoreResult<()> {
    secrets.set(&SecretKey::AccessToken(id), &tokens.access)?;
    let optional = [
        (SecretKey::RefreshToken(id), &tokens.refresh),
        (SecretKey::DpopKey(id), &tokens.dpop_key),
        (SecretKey::AppPassword(id), &tokens.app_password),
    ];
    for (key, value) in optional {
        match value {
            Some(v) => secrets.set(&key, v)?,
            None => secrets.delete(&key)?,
        }
    }
    Ok(())
}

fn validate(db: &Db, new: &NewAccount) -> CoreResult<()> {
    let p = new.platform;
    if !p.is_offered() {
        return Err(CoreError::Invalid(format!("{p} is not supported")));
    }
    if p.is_manual_only() {
        return Err(CoreError::Invalid(format!(
            "{p} accounts cannot be connected; use Assisted Manual mode"
        )));
    }
    if new.remote_account_id.trim().is_empty() || new.handle.trim().is_empty() {
        return Err(CoreError::Invalid("account id and handle are required".into()));
    }
    match new.credential_id {
        None if p.requires_client_id() => Err(CoreError::Invalid(format!("{p} accounts need developer credentials"))),
        None => Ok(()),
        Some(cid) => {
            let cred = credentials::get(db, cid)?;
            if cred.platform != p {
                return Err(CoreError::Invalid(format!(
                    "credential is for {}, not {p}",
                    cred.platform
                )));
            }
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountStatus {
    Active,
    NeedsReauth,
    Disconnected,
}

impl FromStr for AccountStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "active" => Ok(AccountStatus::Active),
            "needs_reauth" => Ok(AccountStatus::NeedsReauth),
            "disconnected" => Ok(AccountStatus::Disconnected),
            other => Err(format!("unknown account status: {other:?}")),
        }
    }
}

impl AccountStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            AccountStatus::Active => "active",
            AccountStatus::NeedsReauth => "needs_reauth",
            AccountStatus::Disconnected => "disconnected",
        }
    }
}

/// Identity and metadata returned by a successful connect.
#[derive(Debug, Clone)]
pub struct NewAccount {
    pub platform: PlatformId,
    pub credential_id: Option<Uuid>,
    pub remote_account_id: String,
    pub handle: String,
    pub display_name: Option<String>,
    pub server_url: Option<String>,
    pub scopes_granted: Vec<String>,
    pub access_expires_at: Option<String>,
    pub refresh_expires_at: Option<String>,
}

/// Token material from a connect or refresh. Absent optional fields are deleted
/// from the keychain so stale tokens never linger.
#[derive(Debug, Clone)]
pub struct AccountTokens {
    pub access: SecretString,
    pub refresh: Option<SecretString>,
    pub dpop_key: Option<SecretString>,
    pub app_password: Option<SecretString>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectedAccount {
    pub id: Uuid,
    pub platform: PlatformId,
    pub credential_id: Option<Uuid>,
    pub remote_account_id: String,
    pub handle: String,
    pub display_name: Option<String>,
    pub server_url: Option<String>,
    pub scopes_granted: Vec<String>,
    pub access_expires_at: Option<String>,
    pub refresh_expires_at: Option<String>,
    pub status: AccountStatus,
    pub created_at: String,
    pub updated_at: String,
}

/// Insert a new account or refresh an existing one (same platform and remote id),
/// writing tokens to the keychain inside the same transaction.
pub fn upsert_connected(
    db: &mut Db,
    secrets: &dyn SecretStore,
    new: NewAccount,
    tokens: &AccountTokens,
) -> CoreResult<ConnectedAccount> {
    validate(db, &new)?;
    let now = now_rfc3339();
    let scopes = new.scopes_granted.join(" ");
    let tx = db.conn_mut().transaction()?;
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM connected_account WHERE platform = ?1 AND remote_account_id = ?2",
            params![new.platform.as_str(), new.remote_account_id],
            |r| r.get(0),
        )
        .optional()?;
    let id = match existing {
        Some(raw) => {
            let id = Uuid::parse_str(&raw).map_err(|e| CoreError::Invalid(e.to_string()))?;
            tx.execute(
                "UPDATE connected_account SET credential_id = ?2, handle = ?3, display_name = ?4, server_url = ?5,
                 scopes_granted = ?6, token_ref = ?7, access_expires_at = ?8, refresh_expires_at = ?9,
                 status = 'active', updated_at = ?10 WHERE id = ?1",
                params![
                    raw,
                    new.credential_id.map(|c| c.to_string()),
                    new.handle,
                    new.display_name,
                    new.server_url,
                    scopes,
                    format!("acct:{id}"),
                    new.access_expires_at,
                    new.refresh_expires_at,
                    now
                ],
            )?;
            id
        }
        None => {
            let id = new_id();
            tx.execute(
                "INSERT INTO connected_account (id, platform, credential_id, remote_account_id, handle, display_name,
                 server_url, scopes_granted, token_ref, access_expires_at, refresh_expires_at, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'active', ?12, ?12)",
                params![
                    id.to_string(),
                    new.platform.as_str(),
                    new.credential_id.map(|c| c.to_string()),
                    new.remote_account_id,
                    new.handle,
                    new.display_name,
                    new.server_url,
                    scopes,
                    format!("acct:{id}"),
                    new.access_expires_at,
                    new.refresh_expires_at,
                    now
                ],
            )?;
            id
        }
    };
    write_tokens(secrets, id, tokens)?; // on error the transaction rolls back on drop
    tx.commit()?;
    get(db, id)
}

/// Add (or reactivate) an Assisted Manual account: a name to post as, with no sign-in, no
/// credential, and nothing in the keychain.
pub fn add_manual(db: &mut Db, platform: PlatformId, handle: &str) -> CoreResult<ConnectedAccount> {
    if !platform.is_manual_only() {
        return Err(CoreError::Invalid(format!(
            "{platform} accounts are connected by signing in"
        )));
    }
    let handle = handle.trim();
    if handle.is_empty() {
        return Err(CoreError::Invalid("account id and handle are required".into()));
    }
    let remote = handle.to_lowercase();
    let now = now_rfc3339();
    let tx = db.conn_mut().transaction()?;
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM connected_account WHERE platform = ?1 AND remote_account_id = ?2",
            params![platform.as_str(), remote],
            |r| r.get(0),
        )
        .optional()?;
    let id = match existing {
        Some(raw) => {
            tx.execute(
                "UPDATE connected_account SET handle = ?2, status = 'active', token_ref = NULL, updated_at = ?3
                 WHERE id = ?1",
                params![raw, handle, now],
            )?;
            Uuid::parse_str(&raw).map_err(|e| CoreError::Invalid(e.to_string()))?
        }
        None => {
            let id = new_id();
            tx.execute(
                "INSERT INTO connected_account (id, platform, credential_id, remote_account_id, handle,
                 scopes_granted, token_ref, status, created_at, updated_at)
                 VALUES (?1, ?2, NULL, ?3, ?4, '', NULL, 'active', ?5, ?5)",
                params![id.to_string(), platform.as_str(), remote, handle, now],
            )?;
            id
        }
    };
    tx.commit()?;
    get(db, id)
}

pub fn get(db: &Db, id: Uuid) -> CoreResult<ConnectedAccount> {
    db.conn()
        .query_row(&format!("{SELECT} WHERE id = ?1"), [id.to_string()], from_row)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("account {id}")))
}

/// All accounts that are not disconnected, oldest first.
pub fn list_active(db: &Db) -> CoreResult<Vec<ConnectedAccount>> {
    let mut stmt = db.conn().prepare(&format!(
        "{SELECT} WHERE status != 'disconnected' ORDER BY created_at, id"
    ))?;
    let rows = stmt.query_map([], from_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn set_status(db: &Db, id: Uuid, status: AccountStatus) -> CoreResult<()> {
    let n = db.conn().execute(
        "UPDATE connected_account SET status = ?2, updated_at = ?3 WHERE id = ?1",
        params![id.to_string(), status.as_str(), now_rfc3339()],
    )?;
    if n == 0 {
        return Err(CoreError::NotFound(format!("account {id}")));
    }
    Ok(())
}

/// Replace tokens after a refresh and mark the account active.
pub fn store_tokens(
    db: &Db,
    secrets: &dyn SecretStore,
    id: Uuid,
    tokens: &AccountTokens,
    access_expires_at: Option<String>,
) -> CoreResult<()> {
    get(db, id)?;
    write_tokens(secrets, id, tokens)?;
    db.conn().execute(
        "UPDATE connected_account SET access_expires_at = ?2, status = 'active', updated_at = ?3 WHERE id = ?1",
        params![id.to_string(), access_expires_at, now_rfc3339()],
    )?;
    Ok(())
}

/// Store non-secret auth metadata (JSON). Must never contain tokens.
pub fn set_auth_meta(db: &Db, id: Uuid, json: &str) -> CoreResult<()> {
    let n = db.conn().execute(
        "UPDATE connected_account SET auth_meta_json = ?2, updated_at = ?3 WHERE id = ?1",
        params![id.to_string(), json, now_rfc3339()],
    )?;
    if n == 0 {
        return Err(CoreError::NotFound(format!("account {id}")));
    }
    Ok(())
}

pub fn auth_meta(db: &Db, id: Uuid) -> CoreResult<Option<String>> {
    db.conn()
        .query_row(
            "SELECT auth_meta_json FROM connected_account WHERE id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("account {id}")))
}

pub fn read_access_token(db: &Db, secrets: &dyn SecretStore, id: Uuid) -> CoreResult<Option<SecretString>> {
    if get(db, id)?.status == AccountStatus::Disconnected {
        return Ok(None);
    }
    Ok(secrets.get(&SecretKey::AccessToken(id))?)
}

/// Delete every keychain entry, mark the account disconnected, and cancel its
/// unfinished jobs. Remote revocation is the adapter's job and happens first.
pub fn disconnect(db: &mut Db, secrets: &dyn SecretStore, id: Uuid) -> CoreResult<()> {
    get(db, id)?;
    for key in SecretKey::all_for_account(id) {
        secrets.delete(&key)?;
    }
    let now = now_rfc3339();
    let tx = db.conn_mut().transaction()?;
    tx.execute(
        "UPDATE connected_account SET status = 'disconnected', token_ref = NULL, updated_at = ?2 WHERE id = ?1",
        params![id.to_string(), now],
    )?;
    tx.execute(
        "UPDATE publish_job SET status = 'canceled', updated_at = ?2
         WHERE account_id = ?1 AND status IN ('scheduled', 'pending', 'processing', 'needs_reauth')",
        params![id.to_string(), now],
    )?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_meta_round_trips_and_requires_account() {
        let (mut db, secrets) = setup();
        let acct = upsert_connected(&mut db, &secrets, bsky("did:plc:meta"), &tokens("a", None)).unwrap();
        assert_eq!(auth_meta(&db, acct.id).unwrap(), None);
        set_auth_meta(&db, acct.id, r#"{"client_id":"x"}"#).unwrap();
        assert_eq!(
            auth_meta(&db, acct.id).unwrap().as_deref(),
            Some(r#"{"client_id":"x"}"#)
        );
        assert!(matches!(
            set_auth_meta(&db, new_id(), "{}"),
            Err(CoreError::NotFound(_))
        ));
        assert!(matches!(auth_meta(&db, new_id()), Err(CoreError::NotFound(_))));
    }
    use crate::credentials::{self, NewClientCredential};
    use crate::secrets::{FailingSecretStore, MemorySecretStore};
    use crate::CoreError;

    fn setup() -> (Db, MemorySecretStore) {
        (Db::open_in_memory().expect("db"), MemorySecretStore::new())
    }

    fn bsky(remote: &str) -> NewAccount {
        NewAccount {
            platform: PlatformId::Bluesky,
            credential_id: None,
            remote_account_id: remote.into(),
            handle: "alice.bsky.social".into(),
            display_name: Some("Alice".into()),
            server_url: Some("https://pds.example".into()),
            scopes_granted: vec!["atproto".into(), "transition:generic".into()],
            access_expires_at: Some("2026-12-10T21:00:00Z".into()),
            refresh_expires_at: Some("2026-12-24T20:00:00Z".into()),
        }
    }

    fn tokens(access: &str, refresh: Option<&str>) -> AccountTokens {
        AccountTokens {
            access: SecretString::new(access),
            refresh: refresh.map(SecretString::new),
            dpop_key: Some(SecretString::new("{\"kty\":\"EC\"}")),
            app_password: None,
        }
    }

    #[test]
    fn manual_accounts_are_saved_without_any_secret() {
        let (mut db, secrets) = setup();
        let a = add_manual(&mut db, PlatformId::Instagram, "Me.Reels").unwrap();
        assert_eq!(a.platform, PlatformId::Instagram);
        assert_eq!(a.handle, "Me.Reels");
        assert_eq!(a.remote_account_id, "me.reels");
        assert_eq!(a.credential_id, None);
        assert_eq!(a.status, AccountStatus::Active);
        let token_ref: Option<String> = db
            .conn()
            .query_row(
                "SELECT token_ref FROM connected_account WHERE id = ?1",
                [a.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(token_ref, None);
        assert!(SecretKey::all_for_account(a.id)
            .iter()
            .all(|k| secrets.get(k).unwrap().is_none()));
        assert_eq!(
            add_manual(&mut db, PlatformId::Instagram, "me.reels").unwrap().id,
            a.id,
            "one row per account"
        );
        disconnect(&mut db, &secrets, a.id).unwrap();
        let again = add_manual(&mut db, PlatformId::Instagram, "me.reels").unwrap();
        assert_eq!(
            (again.id, again.status),
            (a.id, AccountStatus::Active),
            "re-adding reactivates"
        );
    }

    #[test]
    fn only_manual_platforms_take_manual_accounts() {
        let (mut db, secrets) = setup();
        assert!(add_manual(&mut db, PlatformId::Youtube, "mine").is_err());
        assert!(add_manual(&mut db, PlatformId::Instagram, "  ").is_err());
        let ig = NewAccount {
            platform: PlatformId::Instagram,
            ..bsky("me.reels")
        };
        assert!(upsert_connected(&mut db, &secrets, ig, &tokens("t", None)).is_err());
        let fb = NewAccount {
            platform: PlatformId::FacebookPage,
            ..bsky("P1")
        };
        assert!(upsert_connected(&mut db, &secrets, fb, &tokens("t", None)).is_err());
    }

    #[test]
    fn connect_stores_tokens_in_keychain_only() {
        let (mut db, secrets) = setup();
        let a = upsert_connected(
            &mut db,
            &secrets,
            bsky("did:plc:alice"),
            &tokens("acc-1", Some("ref-1")),
        )
        .expect("connect");
        assert_eq!(a.status, AccountStatus::Active);
        assert_eq!(a.scopes_granted, vec!["atproto", "transition:generic"]);
        assert_eq!(secrets.len(), 3);
        assert_eq!(
            read_access_token(&db, &secrets, a.id)
                .expect("r")
                .map(|s| s.expose().to_owned()),
            Some("acc-1".into())
        );
        let dump: String = db
            .conn()
            .query_row(
                "SELECT group_concat(coalesce(token_ref,'') || scopes_granted || handle) FROM connected_account",
                [],
                |r| r.get(0),
            )
            .expect("dump");
        assert!(!dump.contains("acc-1") && !dump.contains("ref-1"));
        assert_eq!(get(&db, a.id).expect("get"), a);
    }

    #[test]
    fn reconnect_updates_same_row_and_drops_stale_tokens() {
        let (mut db, secrets) = setup();
        let a = upsert_connected(
            &mut db,
            &secrets,
            bsky("did:plc:alice"),
            &tokens("acc-1", Some("ref-1")),
        )
        .expect("1");
        set_status(&db, a.id, AccountStatus::NeedsReauth).expect("status");
        let mut again = bsky("did:plc:alice");
        again.handle = "alice.example.com".into();
        let b = upsert_connected(&mut db, &secrets, again, &tokens("acc-2", None)).expect("2");
        assert_eq!(a.id, b.id, "same account row");
        assert_eq!(b.handle, "alice.example.com");
        assert_eq!(b.status, AccountStatus::Active);
        assert_eq!(
            secrets.get(&SecretKey::RefreshToken(a.id)).expect("g"),
            None,
            "stale refresh deleted"
        );
        assert_eq!(
            read_access_token(&db, &secrets, a.id)
                .expect("r")
                .map(|s| s.expose().to_owned()),
            Some("acc-2".into())
        );
        assert_eq!(list_active(&db).expect("list").len(), 1);
    }

    #[test]
    fn keychain_failure_rolls_back_new_account() {
        let mut db = Db::open_in_memory().expect("db");
        let r = upsert_connected(&mut db, &FailingSecretStore, bsky("did:plc:alice"), &tokens("a", None));
        assert!(matches!(r, Err(CoreError::Secret(_))));
        assert!(list_active(&db).expect("list").is_empty());
    }

    #[test]
    fn validation() {
        let (mut db, secrets) = setup();
        let t = tokens("a", None);
        let blank = NewAccount {
            remote_account_id: " ".into(),
            ..bsky("x")
        };
        assert!(matches!(
            upsert_connected(&mut db, &secrets, blank, &t),
            Err(CoreError::Invalid(_))
        ));
        let x = NewAccount {
            platform: PlatformId::X,
            ..bsky("x")
        };
        assert!(matches!(
            upsert_connected(&mut db, &secrets, x, &t),
            Err(CoreError::Invalid(_))
        ));
        let yt_no_cred = NewAccount {
            platform: PlatformId::Youtube,
            ..bsky("UC1")
        };
        assert!(matches!(
            upsert_connected(&mut db, &secrets, yt_no_cred, &t),
            Err(CoreError::Invalid(_))
        ));
        assert!(secrets.is_empty());
    }

    #[test]
    fn credential_platform_must_match() {
        let (mut db, secrets) = setup();
        let c = credentials::create(
            &mut db,
            &secrets,
            NewClientCredential {
                platform: PlatformId::Tiktok,
                client_id: "aw1".into(),
                client_secret: Some(SecretString::new("s")),
                redirect_mode: None,
                redirect_port: None,
                instance_url: None,
            },
        )
        .expect("cred");
        let wrong = NewAccount {
            platform: PlatformId::Youtube,
            credential_id: Some(c.id),
            ..bsky("UC1")
        };
        assert!(matches!(
            upsert_connected(&mut db, &secrets, wrong, &tokens("a", None)),
            Err(CoreError::Invalid(_))
        ));
        let missing = NewAccount {
            platform: PlatformId::Tiktok,
            credential_id: Some(Uuid::now_v7()),
            ..bsky("t1")
        };
        assert!(matches!(
            upsert_connected(&mut db, &secrets, missing, &tokens("a", None)),
            Err(CoreError::NotFound(_))
        ));
        let ok = NewAccount {
            platform: PlatformId::Tiktok,
            credential_id: Some(c.id),
            ..bsky("t1")
        };
        upsert_connected(&mut db, &secrets, ok, &tokens("a", None)).expect("matching platform ok");
    }

    #[test]
    fn store_tokens_after_refresh_reactivates() {
        let (mut db, secrets) = setup();
        let a = upsert_connected(
            &mut db,
            &secrets,
            bsky("did:plc:alice"),
            &tokens("acc-1", Some("ref-1")),
        )
        .expect("1");
        set_status(&db, a.id, AccountStatus::NeedsReauth).expect("status");
        store_tokens(
            &db,
            &secrets,
            a.id,
            &tokens("acc-9", Some("ref-9")),
            Some("2026-12-11T00:00:00Z".into()),
        )
        .expect("store");
        let b = get(&db, a.id).expect("get");
        assert_eq!(b.status, AccountStatus::Active);
        assert_eq!(b.access_expires_at.as_deref(), Some("2026-12-11T00:00:00Z"));
        assert_eq!(
            read_access_token(&db, &secrets, a.id)
                .expect("r")
                .map(|s| s.expose().to_owned()),
            Some("acc-9".into())
        );
    }

    #[test]
    fn disconnect_wipes_secrets_and_cancels_open_jobs() {
        let (mut db, secrets) = setup();
        let a = upsert_connected(
            &mut db,
            &secrets,
            bsky("did:plc:alice"),
            &tokens("acc-1", Some("ref-1")),
        )
        .expect("1");
        db.conn()
            .execute_batch(&format!(
                "INSERT INTO video (id, source_path, size_bytes, created_at, updated_at) VALUES ('v','/v.mp4',1,'t','t');
                 INSERT INTO publish_job (id, batch_id, video_id, account_id, platform, status, idempotency_key, created_at, updated_at)
                   VALUES ('j1','b','v','{id}','bluesky','scheduled','k1','t','t');
                 INSERT INTO publish_job (id, batch_id, video_id, account_id, platform, status, idempotency_key, created_at, updated_at)
                   VALUES ('j2','b2','v','{id}','bluesky','published','k2','t','t');",
                id = a.id
            ))
            .expect("jobs");
        disconnect(&mut db, &secrets, a.id).expect("disconnect");
        assert!(secrets.is_empty());
        assert_eq!(get(&db, a.id).expect("get").status, AccountStatus::Disconnected);
        assert!(list_active(&db).expect("list").is_empty());
        let s1: String = db
            .conn()
            .query_row("SELECT status FROM publish_job WHERE id='j1'", [], |r| r.get(0))
            .expect("j1");
        let s2: String = db
            .conn()
            .query_row("SELECT status FROM publish_job WHERE id='j2'", [], |r| r.get(0))
            .expect("j2");
        assert_eq!(s1, "canceled");
        assert_eq!(s2, "published", "history untouched");
        assert_eq!(read_access_token(&db, &secrets, a.id).expect("r"), None);
    }

    #[test]
    fn disconnect_keeps_account_when_keychain_fails() {
        let (mut db, secrets) = setup();
        let a = upsert_connected(&mut db, &secrets, bsky("did:plc:alice"), &tokens("acc-1", None)).expect("1");
        assert!(matches!(
            disconnect(&mut db, &FailingSecretStore, a.id),
            Err(CoreError::Secret(_))
        ));
        assert_eq!(get(&db, a.id).expect("get").status, AccountStatus::Active);
    }

    #[test]
    fn unknown_ids_are_not_found() {
        let (mut db, secrets) = setup();
        let id = Uuid::now_v7();
        assert!(matches!(get(&db, id), Err(CoreError::NotFound(_))));
        assert!(matches!(
            set_status(&db, id, AccountStatus::Active),
            Err(CoreError::NotFound(_))
        ));
        assert!(matches!(disconnect(&mut db, &secrets, id), Err(CoreError::NotFound(_))));
        assert!(matches!(
            store_tokens(&db, &secrets, id, &tokens("a", None), None),
            Err(CoreError::NotFound(_))
        ));
    }
}
