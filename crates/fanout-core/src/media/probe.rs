//! Describe a source video with `ffprobe` (arguments as an array, never a shell; file
//! protocol only, so crafted inputs cannot pull remote resources).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, CoreResult};

pub const ALLOWED_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv", "mpg", "mpeg"];
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoStream {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    /// Clockwise display rotation in degrees: 0, 90, 180, or 270.
    pub rotation: u32,
    pub fps: Option<f64>,
}

impl VideoStream {
    /// Width and height as displayed (rotation applied).
    pub fn display_size(&self) -> (u32, u32) {
        todo!()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioStream {
    pub codec: String,
    pub channels: Option<u32>,
    pub sample_rate: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub size_bytes: u64,
    pub duration_ms: Option<u64>,
    pub container: String,
    pub video: Option<VideoStream>,
    pub audio: Option<AudioStream>,
}

/// Accept only absolute paths to existing regular files with a known video extension.
pub fn validate_source_path(_raw: &str) -> CoreResult<PathBuf> {
    todo!()
}

pub fn ffprobe_args(_path: &Path) -> Vec<OsString> {
    todo!()
}

pub fn parse_ffprobe(_json: &str, _size_bytes: u64) -> CoreResult<MediaInfo> {
    let _ = (Value::Null, CoreError::Invalid(String::new()));
    todo!()
}

pub async fn probe(_ffprobe: &Path, _path: &Path) -> CoreResult<MediaInfo> {
    let _ = PROBE_TIMEOUT;
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LANDSCAPE: &str = r#"{
      "streams": [
        {"index":0,"codec_type":"video","codec_name":"h264","width":1920,"height":1080,
         "avg_frame_rate":"30000/1001","r_frame_rate":"30000/1001","disposition":{"attached_pic":0}},
        {"index":1,"codec_type":"audio","codec_name":"aac","channels":2,"sample_rate":"48000"}
      ],
      "format": {"format_name":"mov,mp4,m4a,3gp,3g2,mj2","duration":"12.345600","size":"1000"}
    }"#;

    #[test]
    fn parses_streams_and_format() {
        let m = parse_ffprobe(LANDSCAPE, 5_000_000).unwrap();
        assert_eq!(m.size_bytes, 5_000_000);
        assert_eq!(m.duration_ms, Some(12_346));
        assert_eq!(m.container, "mov,mp4,m4a,3gp,3g2,mj2");
        let v = m.video.unwrap();
        assert_eq!((v.codec.as_str(), v.width, v.height, v.rotation), ("h264", 1920, 1080, 0));
        assert!((v.fps.unwrap() - 29.97).abs() < 0.01);
        assert_eq!(v.display_size(), (1920, 1080));
        let a = m.audio.unwrap();
        assert_eq!((a.codec.as_str(), a.channels, a.sample_rate), ("aac", Some(2), Some(48_000)));
    }

    #[test]
    fn rotation_from_display_matrix_or_tag_swaps_display_size() {
        let matrix = r#"{"streams":[{"codec_type":"video","codec_name":"hevc","width":1920,"height":1080,
            "avg_frame_rate":"0/0","r_frame_rate":"60/1","side_data_list":[{"side_data_type":"Display Matrix","rotation":-90}]}],
            "format":{"format_name":"mov","duration":"1.0"}}"#;
        let v = parse_ffprobe(matrix, 1).unwrap().video.unwrap();
        assert_eq!(v.rotation, 270);
        assert_eq!(v.display_size(), (1080, 1920));
        assert_eq!(v.fps, Some(60.0), "falls back to r_frame_rate when avg is 0/0");

        let tag = r#"{"streams":[{"codec_type":"video","codec_name":"h264","width":640,"height":480,
            "tags":{"rotate":"180"}}],"format":{"format_name":"mp4"}}"#;
        let v = parse_ffprobe(tag, 1).unwrap().video.unwrap();
        assert_eq!(v.rotation, 180);
        assert_eq!(v.display_size(), (640, 480));
        assert_eq!(v.fps, None);
    }

    #[test]
    fn cover_art_is_not_the_video_stream() {
        let json = r#"{"streams":[
            {"codec_type":"video","codec_name":"mjpeg","width":600,"height":600,"disposition":{"attached_pic":1}},
            {"codec_type":"audio","codec_name":"mp3"}],
            "format":{"format_name":"mp3","duration":"3.0"}}"#;
        let m = parse_ffprobe(json, 1).unwrap();
        assert!(m.video.is_none());
        assert_eq!(m.audio.unwrap().codec, "mp3");
    }

    #[test]
    fn malformed_output_is_invalid() {
        for bad in ["", "not json", r#"{"streams":[]}"#, r#"{"format":{}}"#] {
            assert!(matches!(parse_ffprobe(bad, 1), Err(CoreError::Invalid(_))), "{bad}");
        }
    }

    #[test]
    fn args_force_file_protocol_and_json_output() {
        let args = ffprobe_args(Path::new("/videos/-tricky name.mp4"));
        let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let pos = |s: &str| args.iter().position(|a| a == s).unwrap();
        assert_eq!(args[pos("-protocol_whitelist") + 1], "file");
        assert_eq!(args[pos("-print_format") + 1], "json");
        assert!(args.contains(&"-show_streams".to_owned()) && args.contains(&"-show_format".to_owned()));
        assert_eq!(args.last().unwrap(), "file:/videos/-tricky name.mp4");
        assert_eq!(args[args.len() - 2], "-i");
    }

    #[test]
    fn source_path_validation() {
        let dir = tempfile::tempdir().unwrap();
        let ok = dir.path().join("clip.MP4");
        std::fs::write(&ok, b"x").unwrap();
        let canonical = validate_source_path(ok.to_str().unwrap()).unwrap();
        assert_eq!(canonical, ok.canonicalize().unwrap());

        let txt = dir.path().join("notes.txt");
        std::fs::write(&txt, b"x").unwrap();
        let missing = dir.path().join("gone.mp4");
        for bad in [
            txt.to_str().unwrap(),
            missing.to_str().unwrap(),
            dir.path().to_str().unwrap(),
            "relative/clip.mp4",
            "",
        ] {
            assert!(matches!(validate_source_path(bad), Err(CoreError::Invalid(_))), "{bad}");
        }
    }

    #[tokio::test]
    async fn probe_reports_missing_ffprobe() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.mp4");
        std::fs::write(&f, b"x").unwrap();
        let r = probe(Path::new("/definitely/not/ffprobe"), &f).await;
        assert!(matches!(r, Err(CoreError::NotFound(_))), "{r:?}");
    }

    #[tokio::test]
    async fn probe_rejects_non_media_files() {
        let Some(ffprobe) = real_tool("ffprobe") else { return };
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("fake.mp4");
        std::fs::write(&f, b"this is not a video").unwrap();
        assert!(matches!(probe(&ffprobe, &f).await, Err(CoreError::Invalid(_))));
    }

    /// Real ffmpeg integration: set FANOUT_FFMPEG_TEST=1 (CI does on Linux).
    #[tokio::test]
    async fn probes_a_real_generated_clip() {
        let (Some(ffmpeg), Some(ffprobe)) = (real_tool("ffmpeg"), real_tool("ffprobe")) else { return };
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("clip.mp4");
        let status = std::process::Command::new(ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=25:duration=1"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=1"])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
            .arg(&out)
            .status()
            .unwrap();
        assert!(status.success());
        let m = probe(&ffprobe, &out).await.unwrap();
        let v = m.video.unwrap();
        assert_eq!((v.codec.as_str(), v.width, v.height), ("h264", 320, 240));
        assert_eq!(m.audio.unwrap().codec, "aac");
        assert!((900..=1100).contains(&m.duration_ms.unwrap()));
        assert_eq!(m.size_bytes, std::fs::metadata(&out).unwrap().len());
    }

    fn real_tool(name: &str) -> Option<PathBuf> {
        if std::env::var("FANOUT_FFMPEG_TEST").ok().as_deref() != Some("1") {
            return None;
        }
        let path = std::env::var_os("PATH")?;
        let found = std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file());
        assert!(found.is_some(), "FANOUT_FFMPEG_TEST=1 but {name} is not on PATH");
        found
    }
}
