//! SQLite connection setup and schema migrations.

use crate::CoreResult;
use rusqlite::Connection;
pub use rusqlite::Error as SqlError;
use rusqlite_migration::{Migrations, M};
use std::path::Path;

/// Ordered schema migrations. Append only; never edit a shipped migration.
pub fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(include_str!("migrations/0001_init.sql")),
        M::up(include_str!("migrations/0002_auth_meta.sql")),
    ])
}

/// An open, migrated database.
pub struct Db {
    conn: Connection,
}

impl Db {
    /// Open (creating if needed) the database file, restrict it to the current
    /// user, apply pragmas, and migrate to the latest schema.
    pub fn open(path: &Path) -> CoreResult<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        create_private_file(path)?;
        let conn = Connection::open(path)?;
        // journal_mode returns a row, so it is read rather than executed.
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.execute_batch("PRAGMA synchronous = NORMAL;")?;
        Self::finish(conn)
    }

    /// In-memory database for tests.
    pub fn open_in_memory() -> CoreResult<Self> {
        Self::finish(Connection::open_in_memory()?)
    }

    fn finish(mut conn: Connection) -> CoreResult<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        migrations().to_latest(&mut conn)?;
        Ok(Self { conn })
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// Current schema version (number of applied migrations).
    pub fn schema_version(&self) -> CoreResult<i64> {
        Ok(self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }
}

/// True when `e` is a UNIQUE or PRIMARY KEY constraint failure.
pub(crate) fn is_unique_violation(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _)
            if f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                || f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY
    )
}

/// Read a text column and parse it, reporting parse failures as conversion errors.
pub(crate) fn parse_col<T>(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<T>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    let raw: String = row.get(idx)?;
    raw.parse::<T>()
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, e.to_string().into()))
}

/// Like [`parse_col`] for nullable columns.
pub(crate) fn parse_opt_col<T>(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<T>>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    match row.get::<_, Option<String>>(idx)? {
        None => Ok(None),
        Some(raw) => raw.parse::<T>().map(Some).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, e.to_string().into())
        }),
    }
}

/// Create the file with mode 0600 (owner only) if it does not exist, and
/// tighten an existing file. SQLite gives its WAL and SHM files the same mode.
#[cfg(unix)]
fn create_private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

/// On Windows the per-user profile directory already restricts access.
#[cfg(not(unix))]
fn create_private_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use regex::Regex;

    fn tables(db: &Db) -> Vec<String> {
        let mut stmt = db
            .conn()
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .expect("prepare");
        stmt.query_map([], |r| r.get(0))
            .expect("query")
            .map(|r| r.expect("row"))
            .collect()
    }

    #[test]
    fn migrations_are_valid() {
        migrations().validate().expect("migrations validate");
    }

    #[test]
    fn fresh_database_has_full_schema() {
        let db = Db::open_in_memory().expect("open");
        assert_eq!(
            tables(&db),
            vec![
                "app_setting",
                "client_credential",
                "connected_account",
                "job_event",
                "publish_job",
                "quota_ledger",
                "rendition",
                "video"
            ]
        );
        assert_eq!(db.schema_version().expect("version"), 2);
    }

    #[test]
    fn foreign_keys_are_enforced() {
        let db = Db::open_in_memory().expect("open");
        let err = db.conn().execute(
            "INSERT INTO rendition (id, video_id, spec_hash, spec_json, created_at) VALUES ('r','missing','h','{}','t')",
            [],
        );
        assert!(err.is_err(), "insert with dangling FK must fail");
    }

    #[test]
    fn no_column_can_hold_a_secret() {
        let db = Db::open_in_memory().expect("open");
        let sensitive = Regex::new(r"(?i)secret|token|password|jwt").expect("regex");
        for table in tables(&db) {
            let mut stmt = db
                .conn()
                .prepare(&format!("PRAGMA table_info({table})"))
                .expect("pragma");
            let cols: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .expect("q")
                .map(|r| r.expect("row"))
                .collect();
            for col in cols {
                if sensitive.is_match(&col) {
                    assert!(col.ends_with("_ref"), "{table}.{col} looks like it stores a secret");
                }
            }
        }
    }

    #[test]
    fn fixed_redirect_requires_port_and_random_forbids_it() {
        let db = Db::open_in_memory().expect("open");
        let ins = |mode: &str, port: Option<i64>, id: &str| {
            db.conn().execute(
                "INSERT INTO client_credential (id, platform, client_id, redirect_mode, redirect_port, instance_url, created_at, updated_at)
                 VALUES (?1, 'linkedin', 'cid', ?2, ?3, ?1, 't', 't')",
                rusqlite::params![id, mode, port],
            )
        };
        assert!(ins("fixed", None, "a").is_err());
        assert!(ins("random", Some(5000), "b").is_err());
        assert!(ins("fixed", Some(80), "c").is_err(), "privileged ports rejected");
        assert!(ins("fixed", Some(53682), "d").is_ok());
        assert!(ins("random", None, "e").is_ok());
    }

    #[test]
    fn file_database_uses_wal_and_reopens() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("fanout.db");
        {
            let db = Db::open(&path).expect("open");
            let mode: String = db
                .conn()
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .expect("pragma");
            assert_eq!(mode.to_lowercase(), "wal");
            let fk: i64 = db
                .conn()
                .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
                .expect("pragma");
            assert_eq!(fk, 1);
            db.conn()
                .execute(
                    "INSERT INTO app_setting (key, value_json, updated_at) VALUES ('k','1','t')",
                    [],
                )
                .expect("insert");
        }
        let db = Db::open(&path).expect("reopen");
        assert_eq!(db.schema_version().expect("version"), 2);
        let n: i64 = db
            .conn()
            .query_row("SELECT count(*) FROM app_setting", [], |r| r.get(0))
            .expect("count");
        assert_eq!(n, 1);
    }

    #[cfg(unix)]
    #[test]
    fn database_file_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("fanout.db");
        let _db = Db::open(&path).expect("open");
        let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}
