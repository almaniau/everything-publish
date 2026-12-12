//! Bring-your-own developer-app credentials (client ID in SQLite, client
//! secret in the keychain). The UI only ever sees `has_secret`.

use crate::db::{is_unique_violation, parse_col, Db};
use crate::ids::{new_id, now_rfc3339};
use crate::platform::{PlatformId, RedirectMode};
use crate::secrets::{SecretKey, SecretStore, SecretString};
use crate::{CoreError, CoreResult};
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::sync::LazyLock;
use uuid::Uuid;

const MAX_CLIENT_ID_LEN: usize = 512;
const SELECT: &str = "SELECT id, platform, client_id, secret_ref, redirect_mode, redirect_port, instance_url, created_at, updated_at FROM client_credential";

#[allow(clippy::expect_used)] // literal pattern, covered by tests
static INSTANCE_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?i:https)://([A-Za-z0-9](?:[A-Za-z0-9.-]*[A-Za-z0-9])?)(:[0-9]{1,5})?/?$").expect("regex")
});

fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ClientCredential> {
    Ok(ClientCredential {
        id: parse_col(r, 0)?,
        platform: parse_col(r, 1)?,
        client_id: r.get(2)?,
        has_secret: r.get::<_, Option<String>>(3)?.is_some(),
        redirect_mode: parse_col(r, 4)?,
        redirect_port: r.get(5)?,
        instance_url: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

struct Validated {
    client_id: String,
    mode: RedirectMode,
    port: Option<u16>,
    instance_url: Option<String>,
}

fn invalid(msg: impl Into<String>) -> CoreError {
    CoreError::Invalid(msg.into())
}

fn validate(new: &NewClientCredential) -> CoreResult<Validated> {
    let p = new.platform;
    if p.is_manual_only() {
        return Err(invalid(format!(
            "{p} has no free API; it is supported through Assisted Manual mode only"
        )));
    }
    if p.credential_platform() != p {
        return Err(invalid(format!(
            "{p} signs in with your Meta app: add the Meta App ID and secret under {} instead",
            p.credential_platform()
        )));
    }
    if !p.requires_client_id() && !p.requires_instance_url() {
        return Err(invalid(format!("{p} needs no developer credentials")));
    }
    let client_id = new.client_id.trim().to_owned();
    if client_id.is_empty() {
        return Err(invalid("client ID is required"));
    }
    if client_id.len() > MAX_CLIENT_ID_LEN {
        return Err(invalid(format!(
            "client ID is longer than {MAX_CLIENT_ID_LEN} characters"
        )));
    }
    if client_id.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid("client ID must not contain spaces or control characters"));
    }
    if p.requires_client_secret() && new.client_secret.is_none() {
        return Err(invalid(format!("{p} requires a client secret")));
    }
    let mode = new.redirect_mode.unwrap_or_else(|| p.default_redirect_mode());
    let port = match (mode, new.redirect_port) {
        (RedirectMode::None, _) => return Err(invalid(format!("{p} needs a loopback redirect"))),
        (RedirectMode::Fixed, None) => return Err(invalid("a fixed redirect needs a port")),
        (RedirectMode::Fixed, Some(port)) if port < 1024 => {
            return Err(invalid("redirect port must be between 1024 and 65535"))
        }
        (RedirectMode::Fixed, Some(port)) => Some(port),
        (RedirectMode::Random, Some(_)) => return Err(invalid("a random-port redirect must not set a port")),
        (RedirectMode::Random, None) => None,
    };
    let instance_url = match (&new.instance_url, p.requires_instance_url()) {
        (Some(url), true) => Some(normalize_instance_url(url)?),
        (None, true) => return Err(invalid(format!("{p} requires an instance URL"))),
        (Some(_), false) => return Err(invalid(format!("{p} does not use an instance URL"))),
        (None, false) => None,
    };
    Ok(Validated {
        client_id,
        mode,
        port,
        instance_url,
    })
}

/// Input for registering a developer app.
#[derive(Debug, Clone)]
pub struct NewClientCredential {
    pub platform: PlatformId,
    pub client_id: String,
    pub client_secret: Option<SecretString>,
    /// `None` uses the platform default.
    pub redirect_mode: Option<RedirectMode>,
    pub redirect_port: Option<u16>,
    pub instance_url: Option<String>,
}

/// Stored credential as exposed to the UI. Contains no secret material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClientCredential {
    pub id: Uuid,
    pub platform: PlatformId,
    pub client_id: String,
    pub has_secret: bool,
    pub redirect_mode: RedirectMode,
    pub redirect_port: Option<u16>,
    pub instance_url: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Normalize a Mastodon instance URL to `https://host[:port]`.
pub fn normalize_instance_url(raw: &str) -> CoreResult<String> {
    let caps = INSTANCE_URL
        .captures(raw.trim())
        .ok_or_else(|| invalid("instance URL must look like https://example.social"))?;
    let host = caps.get(1).map(|m| m.as_str().to_ascii_lowercase()).unwrap_or_default();
    let port = caps.get(2).map(|m| m.as_str()).unwrap_or("");
    Ok(format!("https://{host}{port}"))
}

pub fn create(db: &mut Db, secrets: &dyn SecretStore, new: NewClientCredential) -> CoreResult<ClientCredential> {
    let v = validate(&new)?;
    let id = new_id();
    let key = SecretKey::ClientSecret(id);
    let secret_ref = new.client_secret.as_ref().map(|_| key.entry_name());
    let now = now_rfc3339();
    let tx = db.conn_mut().transaction()?;
    tx.execute(
        "INSERT INTO client_credential (id, platform, client_id, secret_ref, redirect_mode, redirect_port, instance_url, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        params![id.to_string(), new.platform.as_str(), v.client_id, secret_ref, v.mode.as_str(), v.port, v.instance_url, now],
    )
    .map_err(|e| {
        if is_unique_violation(&e) {
            CoreError::Conflict(format!("developer credentials for {} already exist", new.platform))
        } else {
            e.into()
        }
    })?;
    if let Some(secret) = &new.client_secret {
        secrets.set(&key, secret)?; // on error the transaction rolls back on drop
    }
    if let Err(e) = tx.commit() {
        if new.client_secret.is_some() {
            let _ = secrets.delete(&key);
        }
        return Err(e.into());
    }
    get(db, id)
}

pub fn get(db: &Db, id: Uuid) -> CoreResult<ClientCredential> {
    db.conn()
        .query_row(&format!("{SELECT} WHERE id = ?1"), [id.to_string()], from_row)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("credential {id}")))
}

pub fn list(db: &Db) -> CoreResult<Vec<ClientCredential>> {
    let mut stmt = db.conn().prepare(&format!("{SELECT} ORDER BY created_at, id"))?;
    let rows = stmt.query_map([], from_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Replace or clear (`None`) the client secret.
pub fn set_secret(
    db: &mut Db,
    secrets: &dyn SecretStore,
    id: Uuid,
    secret: Option<SecretString>,
) -> CoreResult<ClientCredential> {
    let current = get(db, id)?;
    let key = SecretKey::ClientSecret(id);
    let secret_ref = match &secret {
        Some(s) => {
            secrets.set(&key, s)?;
            Some(key.entry_name())
        }
        None => {
            if current.platform.requires_client_secret() {
                return Err(invalid(format!("{} requires a client secret", current.platform)));
            }
            secrets.delete(&key)?;
            None
        }
    };
    db.conn().execute(
        "UPDATE client_credential SET secret_ref = ?2, updated_at = ?3 WHERE id = ?1",
        params![id.to_string(), secret_ref, now_rfc3339()],
    )?;
    get(db, id)
}

/// Read the client secret for use in a token request. Internal use only.
pub fn read_secret(db: &Db, secrets: &dyn SecretStore, id: Uuid) -> CoreResult<Option<SecretString>> {
    if !get(db, id)?.has_secret {
        return Ok(None);
    }
    Ok(secrets.get(&SecretKey::ClientSecret(id))?)
}

/// Delete the credential and its keychain entry. Refused while accounts use it.
pub fn delete(db: &mut Db, secrets: &dyn SecretStore, id: Uuid) -> CoreResult<()> {
    let current = get(db, id)?;
    let in_use: i64 = db.conn().query_row(
        "SELECT count(*) FROM connected_account WHERE credential_id = ?1 AND status != 'disconnected'",
        [id.to_string()],
        |r| r.get(0),
    )?;
    if in_use > 0 {
        return Err(CoreError::Conflict(format!(
            "{} credentials are used by {in_use} connected account(s); disconnect them first",
            current.platform
        )));
    }
    // Keychain first: if it fails the row stays, so the user can retry without orphaning a secret.
    secrets.delete(&SecretKey::ClientSecret(id))?;
    let tx = db.conn_mut().transaction()?;
    // Disconnected accounts keep their publish history; only the link goes.
    tx.execute(
        "UPDATE connected_account SET credential_id = NULL WHERE credential_id = ?1",
        [id.to_string()],
    )?;
    tx.execute("DELETE FROM client_credential WHERE id = ?1", [id.to_string()])?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::{FailingSecretStore, MemorySecretStore};
    use crate::CoreError;

    fn yt(secret: Option<&str>) -> NewClientCredential {
        NewClientCredential {
            platform: PlatformId::Youtube,
            client_id: "  123-abc.apps.googleusercontent.com ".into(),
            client_secret: secret.map(SecretString::new),
            redirect_mode: None,
            redirect_port: None,
            instance_url: None,
        }
    }

    fn setup() -> (Db, MemorySecretStore) {
        (Db::open_in_memory().expect("db"), MemorySecretStore::new())
    }

    #[test]
    fn instagram_and_facebook_take_no_developer_credentials() {
        let (mut db, secrets) = setup();
        let ig = NewClientCredential {
            platform: PlatformId::Instagram,
            ..yt(Some("s"))
        };
        let e = create(&mut db, &secrets, ig).unwrap_err();
        assert!(e.to_string().contains("Assisted Manual"), "{e}");
        let fb = NewClientCredential {
            platform: PlatformId::FacebookPage,
            redirect_port: Some(53682),
            ..yt(Some("s"))
        };
        assert!(create(&mut db, &secrets, fb).is_err());
        assert!(list(&db).unwrap().is_empty());
    }

    #[test]
    fn create_stores_secret_in_keychain_and_only_a_ref_in_sqlite() {
        let (mut db, secrets) = setup();
        let c = create(&mut db, &secrets, yt(Some("GOCSPX-topsecret"))).expect("create");
        assert_eq!(c.client_id, "123-abc.apps.googleusercontent.com", "trimmed");
        assert!(c.has_secret);
        assert_eq!(c.redirect_mode, RedirectMode::Random, "platform default");
        let stored = secrets
            .get(&SecretKey::ClientSecret(c.id))
            .expect("get")
            .expect("present");
        assert_eq!(stored.expose(), "GOCSPX-topsecret");
        let dump: String = db
            .conn()
            .query_row(
                "SELECT group_concat(quote(client_credential.secret_ref) || client_id) FROM client_credential",
                [],
                |r| r.get(0),
            )
            .expect("dump");
        assert!(!dump.contains("topsecret"));
        assert_eq!(get(&db, c.id).expect("get"), c);
        assert_eq!(
            read_secret(&db, &secrets, c.id)
                .expect("read")
                .map(|s| s.expose().to_owned()),
            Some("GOCSPX-topsecret".into())
        );
    }

    #[test]
    fn serialized_view_has_no_secret() {
        let (mut db, secrets) = setup();
        let c = create(&mut db, &secrets, yt(Some("GOCSPX-topsecret"))).expect("create");
        let json = serde_json::to_string(&c).expect("json");
        assert!(!json.contains("topsecret"));
        assert!(json.contains("\"has_secret\":true"));
    }

    #[test]
    fn keychain_failure_rolls_back_the_row() {
        let mut db = Db::open_in_memory().expect("db");
        let err = create(&mut db, &FailingSecretStore, yt(Some("s"))).expect_err("must fail");
        assert!(matches!(err, CoreError::Secret(_)));
        assert!(list(&db).expect("list").is_empty());
    }

    #[test]
    fn validation_rules() {
        let (mut db, secrets) = setup();
        let cases: Vec<NewClientCredential> = vec![
            NewClientCredential {
                client_id: "   ".into(),
                ..yt(Some("s"))
            },
            NewClientCredential {
                client_id: "a b".into(),
                ..yt(Some("s"))
            },
            NewClientCredential {
                client_id: "x".repeat(513),
                ..yt(Some("s"))
            },
            yt(None), // youtube requires a secret
            NewClientCredential {
                platform: PlatformId::X,
                ..yt(Some("s"))
            },
            NewClientCredential {
                platform: PlatformId::Bluesky,
                ..yt(None)
            },
            NewClientCredential {
                redirect_mode: Some(RedirectMode::Fixed),
                ..yt(Some("s"))
            }, // no port
            NewClientCredential {
                redirect_mode: Some(RedirectMode::Fixed),
                redirect_port: Some(80),
                ..yt(Some("s"))
            },
            NewClientCredential {
                redirect_port: Some(5000),
                ..yt(Some("s"))
            }, // random + port
            NewClientCredential {
                redirect_mode: Some(RedirectMode::None),
                ..yt(Some("s"))
            },
            NewClientCredential {
                instance_url: Some("https://mastodon.social".into()),
                ..yt(Some("s"))
            },
            NewClientCredential {
                platform: PlatformId::Mastodon,
                redirect_mode: Some(RedirectMode::Fixed),
                redirect_port: Some(53682),
                instance_url: None,
                ..yt(None)
            },
        ];
        for (i, c) in cases.into_iter().enumerate() {
            let r = create(&mut db, &secrets, c);
            assert!(matches!(r, Err(CoreError::Invalid(_))), "case {i}: {r:?}");
        }
        assert!(secrets.is_empty(), "no secret written for rejected input");
    }

    #[test]
    fn fixed_port_platforms_default_to_fixed_and_require_port() {
        let (mut db, secrets) = setup();
        let li = NewClientCredential {
            platform: PlatformId::Linkedin,
            client_id: "86abc".into(),
            client_secret: Some(SecretString::new("s")),
            redirect_mode: None,
            redirect_port: Some(53682),
            instance_url: None,
        };
        let c = create(&mut db, &secrets, li).expect("create");
        assert_eq!(c.redirect_mode, RedirectMode::Fixed);
        assert_eq!(c.redirect_port, Some(53682));
    }

    #[test]
    fn mastodon_is_per_instance_and_normalized() {
        let (mut db, secrets) = setup();
        let m = |url: &str| NewClientCredential {
            platform: PlatformId::Mastodon,
            client_id: "abc".into(),
            client_secret: Some(SecretString::new("s")),
            redirect_mode: None,
            redirect_port: Some(53682),
            instance_url: Some(url.into()),
        };
        let a = create(&mut db, &secrets, m("HTTPS://Mastodon.Social/")).expect("a");
        assert_eq!(a.instance_url.as_deref(), Some("https://mastodon.social"));
        let dup = create(&mut db, &secrets, m("https://mastodon.social"));
        assert!(matches!(dup, Err(CoreError::Conflict(_))), "{dup:?}");
        create(&mut db, &secrets, m("https://hachyderm.io")).expect("other instance ok");
        assert_eq!(secrets.len(), 2, "conflict did not leave an orphan secret");
    }

    #[test]
    fn instance_url_normalization() {
        assert_eq!(
            normalize_instance_url("https://example.org").expect("ok"),
            "https://example.org"
        );
        assert_eq!(
            normalize_instance_url(" https://Example.org:8443/ ").expect("ok"),
            "https://example.org:8443"
        );
        for bad in [
            "http://example.org",
            "example.org",
            "https://",
            "https://a.b/path",
            "https://u@a.b",
            "https://a.b?x=1",
            "https://a b.c",
        ] {
            assert!(normalize_instance_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn one_credential_per_platform() {
        let (mut db, secrets) = setup();
        create(&mut db, &secrets, yt(Some("s"))).expect("first");
        assert!(matches!(
            create(&mut db, &secrets, yt(Some("t"))),
            Err(CoreError::Conflict(_))
        ));
        assert_eq!(secrets.len(), 1);
    }

    #[test]
    fn set_secret_replaces_and_clears() {
        let (mut db, secrets) = setup();
        let c = create(
            &mut db,
            &secrets,
            NewClientCredential {
                platform: PlatformId::Mastodon,
                client_id: "abc".into(),
                client_secret: None,
                redirect_mode: None,
                redirect_port: Some(53682),
                instance_url: Some("https://mastodon.social".into()),
            },
        )
        .expect("create");
        assert!(!c.has_secret);
        let c2 = set_secret(&mut db, &secrets, c.id, Some(SecretString::new("new"))).expect("set");
        assert!(c2.has_secret);
        assert_eq!(
            read_secret(&db, &secrets, c.id)
                .expect("r")
                .map(|s| s.expose().to_owned()),
            Some("new".into())
        );
        let c3 = set_secret(&mut db, &secrets, c.id, None).expect("clear");
        assert!(!c3.has_secret);
        assert!(secrets.is_empty());
        assert_eq!(read_secret(&db, &secrets, c.id).expect("r"), None);
    }

    #[test]
    fn clearing_a_required_secret_is_refused() {
        let (mut db, secrets) = setup();
        let c = create(&mut db, &secrets, yt(Some("s"))).expect("create");
        assert!(matches!(
            set_secret(&mut db, &secrets, c.id, None),
            Err(CoreError::Invalid(_))
        ));
        assert_eq!(secrets.len(), 1);
    }

    #[test]
    fn delete_removes_row_and_secret() {
        let (mut db, secrets) = setup();
        let c = create(&mut db, &secrets, yt(Some("s"))).expect("create");
        delete(&mut db, &secrets, c.id).expect("delete");
        assert!(secrets.is_empty());
        assert!(matches!(get(&db, c.id), Err(CoreError::NotFound(_))));
        assert!(matches!(delete(&mut db, &secrets, c.id), Err(CoreError::NotFound(_))));
    }

    #[test]
    fn delete_refused_while_accounts_use_it() {
        let (mut db, secrets) = setup();
        let c = create(&mut db, &secrets, yt(Some("s"))).expect("create");
        db.conn()
            .execute(
                "INSERT INTO connected_account (id, platform, credential_id, remote_account_id, handle, created_at, updated_at)
                 VALUES ('a', 'youtube', ?1, 'UC1', 'me', 't', 't')",
                [c.id.to_string()],
            )
            .expect("account");
        assert!(matches!(delete(&mut db, &secrets, c.id), Err(CoreError::Conflict(_))));
        assert_eq!(secrets.len(), 1, "secret kept");
    }

    #[test]
    fn delete_preserves_history_of_disconnected_accounts() {
        let (mut db, secrets) = setup();
        let c = create(&mut db, &secrets, yt(Some("s"))).expect("create");
        db.conn()
            .execute_batch(&format!(
                "INSERT INTO connected_account (id, platform, credential_id, remote_account_id, handle, status, created_at, updated_at)
                   VALUES ('a', 'youtube', '{id}', 'UC1', 'me', 'disconnected', 't', 't');
                 INSERT INTO video (id, source_path, size_bytes, created_at, updated_at) VALUES ('v','/v.mp4',1,'t','t');
                 INSERT INTO publish_job (id, batch_id, video_id, account_id, platform, status, idempotency_key, created_at, updated_at)
                   VALUES ('j','b','v','a','youtube','published','k','t','t');",
                id = c.id
            ))
            .expect("seed");
        delete(&mut db, &secrets, c.id).expect("delete");
        let jobs: i64 = db
            .conn()
            .query_row("SELECT count(*) FROM publish_job", [], |r| r.get(0))
            .expect("jobs");
        assert_eq!(jobs, 1, "published history kept");
        let cred: Option<String> = db
            .conn()
            .query_row("SELECT credential_id FROM connected_account WHERE id='a'", [], |r| {
                r.get(0)
            })
            .expect("acct");
        assert_eq!(cred, None, "account unlinked, not deleted");
    }

    #[test]
    fn delete_keeps_row_when_keychain_fails() {
        let (mut db, secrets) = setup();
        let c = create(&mut db, &secrets, yt(Some("s"))).expect("create");
        assert!(matches!(
            delete(&mut db, &FailingSecretStore, c.id),
            Err(CoreError::Secret(_))
        ));
        assert!(get(&db, c.id).is_ok(), "row kept so the user can retry");
    }

    #[test]
    fn list_is_ordered_by_creation() {
        let (mut db, secrets) = setup();
        let a = create(&mut db, &secrets, yt(Some("s"))).expect("a");
        let b = create(
            &mut db,
            &secrets,
            NewClientCredential {
                platform: PlatformId::Tiktok,
                client_id: "awxyz".into(),
                client_secret: Some(SecretString::new("t")),
                redirect_mode: None,
                redirect_port: None,
                instance_url: None,
            },
        )
        .expect("b");
        let ids: Vec<Uuid> = list(&db).expect("list").into_iter().map(|c| c.id).collect();
        assert_eq!(ids, vec![a.id, b.id]);
    }

    #[test]
    fn unknown_ids_are_not_found() {
        let (mut db, secrets) = setup();
        let id = Uuid::now_v7();
        assert!(matches!(get(&db, id), Err(CoreError::NotFound(_))));
        assert!(matches!(read_secret(&db, &secrets, id), Err(CoreError::NotFound(_))));
        assert!(matches!(
            set_secret(&mut db, &secrets, id, None),
            Err(CoreError::NotFound(_))
        ));
    }
}
