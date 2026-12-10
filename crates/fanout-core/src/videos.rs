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
                (Some(width), Some(height), Some(codec)) => {
                    Some(VideoStream { codec: codec.clone(), width, height, rotation: 0, fps: self.fps })
                }
                _ => None,
            },
            audio: self.acodec.clone().map(|codec| AudioStream { codec, channels: None, sample_rate: None }),
        }
    }
}

pub fn insert(_db: &Db, _path: &Path, _media: &MediaInfo) -> CoreResult<Video> {
    let _ = (params![], new_id, now_rfc3339, CoreError::Invalid(String::new()));
    todo!()
}

pub fn get(_db: &Db, _id: Uuid) -> CoreResult<Video> {
    todo!()
}

/// Newest first.
pub fn list(_db: &Db) -> CoreResult<Vec<Video>> {
    let _ = parse_col::<Uuid>;
    todo!()
}

pub fn update_metadata(_db: &Db, _id: Uuid, _title: &str, _description: &str, _hashtags: &[String]) -> CoreResult<Video> {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn portrait() -> MediaInfo {
        MediaInfo {
            size_bytes: 1234,
            duration_ms: Some(5000),
            container: "mp4".into(),
            video: Some(VideoStream { codec: "h264".into(), width: 1920, height: 1080, rotation: 90, fps: Some(30.0) }),
            audio: Some(AudioStream { codec: "aac".into(), channels: Some(2), sample_rate: Some(48000) }),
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
        assert!(matches!(update_metadata(&db, v.id, "t", &too_long, &[]), Err(CoreError::Invalid(_))));
        assert!(matches!(update_metadata(&db, new_id(), "t", "d", &[]), Err(CoreError::NotFound(_))));
    }
}
