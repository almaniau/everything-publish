//! Source videos and their shared metadata.

use std::path::Path;

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use uuid::Uuid;

use crate::db::{parse_col, Db};
use crate::error::{CoreError, CoreResult};
use crate::ids::{new_id, now_rfc3339};
use crate::media::probe::{AudioStream, MediaInfo, VideoStream};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Video {
    pub id: Uuid,
    pub source_path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub duration_ms: Option<u64>,
    /// Display size (rotation applied).
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub title: String,
    pub description: String,
    pub hashtags: Vec<String>,
    pub created_at: String,
}

impl Video {
    /// Rebuild the probe result for validation (container is not stored).
    pub fn media_info(&self) -> MediaInfo {
        MediaInfo {
            size_bytes: self.size_bytes,
            duration_ms: self.duration_ms,
            container: String::new(),
            video: match (self.width, self.height, &self.vcodec) {
                (Some(width), Some(height), Some(codec)) => Some(VideoStream {
                    codec: codec.clone(),
                    width,
                    height,
                    rotation: 0,
                    fps: self.fps,
                }),
                _ => None,
            },
            audio: self.acodec.clone().map(|codec| AudioStream {
                codec,
                channels: None,
                sample_rate: None,
            }),
        }
    }
}

const SELECT: &str = "SELECT id, source_path, size_bytes, duration_ms, width, height, fps, vcodec, acodec, title,
    description, hashtags_json, created_at FROM video";

fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Video> {
    let source_path: String = r.get(1)?;
    let file_name = Path::new(&source_path)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let hashtags: String = r.get(11)?;
    let to_u32 = |v: Option<i64>| v.and_then(|n| u32::try_from(n).ok());
    Ok(Video {
        id: parse_col(r, 0)?,
        source_path,
        file_name,
        size_bytes: u64::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
        duration_ms: r.get::<_, Option<i64>>(3)?.and_then(|n| u64::try_from(n).ok()),
        width: to_u32(r.get(4)?),
        height: to_u32(r.get(5)?),
        fps: r.get(6)?,
        vcodec: r.get(7)?,
        acodec: r.get(8)?,
        title: r.get(9)?,
        description: r.get(10)?,
        hashtags: serde_json::from_str(&hashtags).unwrap_or_default(),
        created_at: r.get(12)?,
    })
}

/// Store a probed source. Width and height are stored as displayed (rotation applied).
pub fn insert(db: &Db, path: &Path, media: &MediaInfo) -> CoreResult<Video> {
    let id = new_id();
    let now = now_rfc3339();
    let title = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (width, height) = media.video.as_ref().map(VideoStream::display_size).unzip();
    let size = i64::try_from(media.size_bytes).map_err(|_| CoreError::Invalid("file too large".into()))?;
    let duration = media.duration_ms.and_then(|d| i64::try_from(d).ok());
    db.conn().execute(
        "INSERT INTO video (id, source_path, size_bytes, duration_ms, width, height, rotation, fps, vcodec, acodec,
         title, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
        params![
            id.to_string(),
            path.to_string_lossy(),
            size,
            duration,
            width,
            height,
            media.video.as_ref().map_or(0, |v| v.rotation),
            media.video.as_ref().and_then(|v| v.fps),
            media.video.as_ref().map(|v| v.codec.clone()),
            media.audio.as_ref().map(|a| a.codec.clone()),
            title,
            now
        ],
    )?;
    get(db, id)
}

pub fn get(db: &Db, id: Uuid) -> CoreResult<Video> {
    db.conn()
        .query_row(&format!("{SELECT} WHERE id = ?1"), [id.to_string()], from_row)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("video {id}")))
}

/// Newest first.
pub fn list(db: &Db) -> CoreResult<Vec<Video>> {
    let mut stmt = db
        .conn()
        .prepare(&format!("{SELECT} ORDER BY created_at DESC, id DESC"))?;
    let rows = stmt.query_map([], from_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn update_metadata(db: &Db, id: Uuid, title: &str, description: &str, hashtags: &[String]) -> CoreResult<Video> {
    let title = title.trim();
    if title.chars().count() > 300
        || description.chars().count() > 10_000
        || hashtags.len() > 30
        || hashtags.iter().any(|t| t.chars().count() > 100)
    {
        return Err(CoreError::Invalid(
            "Title, description, or hashtags are too long.".into(),
        ));
    }
    let tags = serde_json::to_string(hashtags).map_err(|e| CoreError::Invalid(e.to_string()))?;
    let n = db.conn().execute(
        "UPDATE video SET title = ?2, description = ?3, hashtags_json = ?4, updated_at = ?5 WHERE id = ?1",
        params![id.to_string(), title, description, tags, now_rfc3339()],
    )?;
    if n == 0 {
        return Err(CoreError::NotFound(format!("video {id}")));
    }
    get(db, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn portrait() -> MediaInfo {
        MediaInfo {
            size_bytes: 1234,
            duration_ms: Some(5000),
            container: "mp4".into(),
            video: Some(VideoStream {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                rotation: 90,
                fps: Some(30.0),
            }),
            audio: Some(AudioStream {
                codec: "aac".into(),
                channels: Some(2),
                sample_rate: Some(48000),
            }),
        }
    }

    #[test]
    fn insert_stores_display_size_and_round_trips() {
        let db = Db::open_in_memory().unwrap();
        let v = insert(&db, Path::new("/videos/clip.mp4"), &portrait()).unwrap();
        assert_eq!((v.width, v.height), (Some(1080), Some(1920)), "rotation applied");
        assert_eq!(v.file_name, "clip.mp4");
        assert_eq!(v.title, "clip", "title defaults to the file stem");
        assert_eq!(get(&db, v.id).unwrap(), v);
        let m = v.media_info();
        assert_eq!(m.video.unwrap().display_size(), (1080, 1920));
        assert_eq!(m.audio.unwrap().codec, "aac");
    }

    #[test]
    fn audio_only_has_no_video_stream() {
        let db = Db::open_in_memory().unwrap();
        let mut m = portrait();
        m.video = None;
        let v = insert(&db, Path::new("/a/b.mp4"), &m).unwrap();
        assert!(v.media_info().video.is_none());
    }

    #[test]
    fn list_is_newest_first_and_get_unknown_is_not_found() {
        let db = Db::open_in_memory().unwrap();
        let a = insert(&db, Path::new("/a.mp4"), &portrait()).unwrap();
        let b = insert(&db, Path::new("/b.mp4"), &portrait()).unwrap();
        let ids: Vec<Uuid> = list(&db).unwrap().iter().map(|v| v.id).collect();
        assert_eq!(ids, vec![b.id, a.id]);
        assert!(matches!(get(&db, new_id()), Err(CoreError::NotFound(_))));
    }

    #[test]
    fn metadata_updates_and_validates() {
        let db = Db::open_in_memory().unwrap();
        let v = insert(&db, Path::new("/a.mp4"), &portrait()).unwrap();
        let tags = vec!["rust".to_string(), "tauri".to_string()];
        let u = update_metadata(&db, v.id, "  Title ", "Desc", &tags).unwrap();
        assert_eq!((u.title.as_str(), u.description.as_str()), ("Title", "Desc"));
        assert_eq!(u.hashtags, tags);
        let too_long = "x".repeat(10_001);
        assert!(matches!(
            update_metadata(&db, v.id, "t", &too_long, &[]),
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            update_metadata(&db, new_id(), "t", "d", &[]),
            Err(CoreError::NotFound(_))
        ));
    }
}
