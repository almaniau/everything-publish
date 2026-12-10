//! Typed application settings persisted as key/JSON rows in `app_setting`.

use crate::db::Db;
use crate::ids::now_rfc3339;
use crate::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// What to do with scheduled jobs whose time passed while the app was closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatchupPolicy {
    /// Show one dialog listing missed posts (default).
    Ask,
    /// Publish every missed post immediately.
    PublishNow,
    /// Publish if late by at most `catchup_skip_hours`, otherwise return to draft.
    SkipIfLate,
}

/// Where the ffmpeg binary came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FfmpegSource {
    Auto,
    Bundled,
    System,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppSettings {
    pub catchup_policy: CatchupPolicy,
    pub catchup_skip_hours: u32,
    pub tray_mode: bool,
    pub launch_at_login: bool,
    pub keep_awake_during_upload: bool,
    pub ffmpeg_source: FfmpegSource,
    pub ffmpeg_path: Option<String>,
    pub renditions_dir: Option<String>,
    pub rendition_retention_days: u32,
    pub max_upload_concurrency: u32,
    pub max_transcode_concurrency: u32,
    pub log_level: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            catchup_policy: CatchupPolicy::Ask,
            catchup_skip_hours: 6,
            tray_mode: true,
            launch_at_login: false,
            keep_awake_during_upload: true,
            ffmpeg_source: FfmpegSource::Auto,
            ffmpeg_path: None,
            renditions_dir: None,
            rendition_retention_days: 7,
            max_upload_concurrency: 3,
            max_transcode_concurrency: 1,
            log_level: "info".to_owned(),
        }
    }
}

impl AppSettings {
    /// Check ranges and cross-field rules. Returns every problem, not just the first.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errs = Vec::new();
        let mut range = |name: &str, v: u32, lo: u32, hi: u32| {
            if !(lo..=hi).contains(&v) {
                errs.push(format!("{name} must be between {lo} and {hi} (got {v})"));
            }
        };
        range("catchup_skip_hours", self.catchup_skip_hours, 1, 168);
        range("rendition_retention_days", self.rendition_retention_days, 0, 365);
        range("max_upload_concurrency", self.max_upload_concurrency, 1, 8);
        range("max_transcode_concurrency", self.max_transcode_concurrency, 1, 4);
        if !LOG_LEVELS.contains(&self.log_level.as_str()) {
            errs.push(format!("log_level must be one of {LOG_LEVELS:?}"));
        }
        if self.ffmpeg_source == FfmpegSource::Custom && self.ffmpeg_path.as_deref().is_none_or(|p| p.trim().is_empty())
        {
            errs.push("ffmpeg_path is required when ffmpeg_source is custom".to_owned());
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs)
        }
    }
}

const LOG_LEVELS: [&str; 5] = ["error", "warn", "info", "debug", "trace"];

fn to_fields(settings: &AppSettings) -> CoreResult<Map<String, Value>> {
    match serde_json::to_value(settings) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(CoreError::Invalid("settings did not serialize to an object".into())),
        Err(e) => Err(CoreError::Invalid(e.to_string())),
    }
}

fn from_fields(map: Map<String, Value>) -> Option<AppSettings> {
    serde_json::from_value(Value::Object(map)).ok()
}

/// Load settings: defaults overlaid with stored values. Unknown keys and
/// malformed stored values are ignored (logged) so a bad row cannot brick startup.
pub fn load(db: &Db) -> CoreResult<AppSettings> {
    let defaults = AppSettings::default();
    let mut current = to_fields(&defaults)?;
    let mut stmt = db.conn().prepare("SELECT key, value_json FROM app_setting")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (key, raw) = row?;
        if !current.contains_key(&key) {
            tracing::debug!(%key, "ignoring unknown setting");
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            tracing::warn!(%key, "ignoring malformed setting");
            continue;
        };
        // Apply one field at a time so a single bad value cannot discard the rest.
        let mut candidate = current.clone();
        candidate.insert(key.clone(), value);
        match from_fields(candidate.clone()) {
            Some(s) if s.validate().is_ok() => current = candidate,
            _ => tracing::warn!(%key, "ignoring invalid setting value"),
        }
    }
    Ok(from_fields(current).unwrap_or(defaults))
}

/// Validate and persist every field atomically.
pub fn save(db: &mut Db, settings: &AppSettings) -> CoreResult<()> {
    settings
        .validate()
        .map_err(|errs| CoreError::Invalid(errs.join("; ")))?;
    let now = now_rfc3339();
    let tx = db.conn_mut().transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO app_setting (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
        )?;
        for (key, value) in to_fields(settings)? {
            stmt.execute(rusqlite::params![key, value.to_string(), now])?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CoreError;

    #[test]
    fn defaults_are_valid() {
        AppSettings::default().validate().expect("defaults valid");
    }

    #[test]
    fn empty_database_loads_defaults() {
        let db = Db::open_in_memory().expect("db");
        assert_eq!(load(&db).expect("load"), AppSettings::default());
    }

    #[test]
    fn save_then_load_round_trips() {
        let mut db = Db::open_in_memory().expect("db");
        let s = AppSettings {
            catchup_policy: CatchupPolicy::SkipIfLate,
            catchup_skip_hours: 12,
            tray_mode: false,
            launch_at_login: true,
            ffmpeg_source: FfmpegSource::Custom,
            ffmpeg_path: Some("/opt/ffmpeg/bin/ffmpeg".into()),
            max_upload_concurrency: 2,
            log_level: "debug".into(),
            ..AppSettings::default()
        };
        save(&mut db, &s).expect("save");
        assert_eq!(load(&db).expect("load"), s);
    }

    #[test]
    fn invalid_settings_are_rejected_with_all_reasons() {
        let s = AppSettings {
            catchup_skip_hours: 0,
            max_upload_concurrency: 0,
            max_transcode_concurrency: 9,
            rendition_retention_days: 400,
            log_level: "loud".into(),
            ffmpeg_source: FfmpegSource::Custom,
            ffmpeg_path: None,
            ..AppSettings::default()
        };
        let errs = s.validate().expect_err("invalid");
        assert_eq!(errs.len(), 6, "{errs:?}");
    }

    #[test]
    fn save_refuses_invalid_and_leaves_store_untouched() {
        let mut db = Db::open_in_memory().expect("db");
        let bad = AppSettings {
            max_upload_concurrency: 0,
            ..AppSettings::default()
        };
        assert!(matches!(save(&mut db, &bad), Err(CoreError::Invalid(_))));
        let n: i64 = db
            .conn()
            .query_row("SELECT count(*) FROM app_setting", [], |r| r.get(0))
            .expect("count");
        assert_eq!(n, 0);
    }

    #[test]
    fn corrupt_or_unknown_rows_fall_back_to_defaults() {
        let db = Db::open_in_memory().expect("db");
        db.conn()
            .execute_batch(
                "INSERT INTO app_setting VALUES ('max_upload_concurrency', '\"many\"', 't');
                 INSERT INTO app_setting VALUES ('retired_setting', 'true', 't');
                 INSERT INTO app_setting VALUES ('tray_mode', 'false', 't');
                 INSERT INTO app_setting VALUES ('catchup_skip_hours', '{not json', 't');",
            )
            .expect("seed");
        let s = load(&db).expect("load");
        assert_eq!(s.max_upload_concurrency, AppSettings::default().max_upload_concurrency);
        assert_eq!(s.catchup_skip_hours, AppSettings::default().catchup_skip_hours);
        assert!(!s.tray_mode, "valid row still applies");
    }

    #[test]
    fn out_of_range_stored_value_is_replaced_by_default() {
        let db = Db::open_in_memory().expect("db");
        db.conn()
            .execute(
                "INSERT INTO app_setting VALUES ('max_upload_concurrency', '50', 't')",
                [],
            )
            .expect("seed");
        let s = load(&db).expect("load");
        assert_eq!(s.max_upload_concurrency, AppSettings::default().max_upload_concurrency);
        s.validate().expect("loaded settings always valid");
    }
}
