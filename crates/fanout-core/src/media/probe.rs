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
        if self.rotation % 180 == 90 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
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
pub fn validate_source_path(raw: &str) -> CoreResult<PathBuf> {
    let invalid = |why: &str| CoreError::Invalid(format!("Cannot use this file: {why}."));
    let path = Path::new(raw);
    if raw.is_empty() || !path.is_absolute() {
        return Err(invalid("the path must be absolute"));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !ALLOWED_EXTENSIONS.contains(&ext.as_str()) {
        return Err(invalid(
            "it is not a supported video type (MP4, MOV, M4V, WebM, MKV, MPEG)",
        ));
    }
    // `dunce` drops the Windows `\\?\` prefix whenever the plain form means the same file.
    let canonical = dunce::canonicalize(path).map_err(|_| invalid("it does not exist"))?;
    if !canonical.is_file() {
        return Err(invalid("it is not a regular file"));
    }
    Ok(canonical)
}

pub fn ffprobe_args(path: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
        "-i",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    let mut input = OsString::from("file:");
    input.push(path.as_os_str());
    args.push(input);
    args
}

fn num_u32(v: &Value) -> Option<u32> {
    match v {
        Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn ratio(s: Option<&str>) -> Option<f64> {
    let (n, d) = s?.split_once('/')?;
    let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
    (n > 0.0 && d > 0.0).then(|| n / d)
}

fn rotation(stream: &Value) -> u32 {
    let from_matrix = stream
        .get("side_data_list")
        .and_then(Value::as_array)
        .and_then(|l| l.iter().find_map(|d| d.get("rotation").and_then(Value::as_f64)));
    let from_tag = || {
        stream
            .pointer("/tags/rotate")
            .and_then(Value::as_str)
            .and_then(|r| r.parse::<f64>().ok())
    };
    let degrees = from_matrix.or_else(from_tag).unwrap_or(0.0).round() as i64;
    // Normalized to [0, 360) in 90-degree steps; values fit in u32.
    u32::try_from(degrees.rem_euclid(360) / 90 * 90).unwrap_or(0)
}

pub fn parse_ffprobe(json: &str, size_bytes: u64) -> CoreResult<MediaInfo> {
    let invalid = || CoreError::Invalid("This file could not be read as a video.".into());
    let v: Value = serde_json::from_str(json).map_err(|_| invalid())?;
    let streams = v.get("streams").and_then(Value::as_array).ok_or_else(invalid)?;
    let format = v.get("format").ok_or_else(invalid)?;
    let kind = |s: &Value, k: &str| s.get("codec_type").and_then(Value::as_str) == Some(k);
    let codec = |s: &Value| {
        s.get("codec_name")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_owned()
    };

    let video = streams
        .iter()
        .find(|s| kind(s, "video") && s.pointer("/disposition/attached_pic").and_then(Value::as_i64) != Some(1))
        .and_then(|s| {
            Some(VideoStream {
                codec: codec(s),
                width: num_u32(s.get("width")?)?,
                height: num_u32(s.get("height")?)?,
                rotation: rotation(s),
                fps: ratio(s.get("avg_frame_rate").and_then(Value::as_str))
                    .or_else(|| ratio(s.get("r_frame_rate").and_then(Value::as_str))),
            })
        });
    let audio = streams.iter().find(|s| kind(s, "audio")).map(|s| AudioStream {
        codec: codec(s),
        channels: s.get("channels").and_then(num_u32),
        sample_rate: s.get("sample_rate").and_then(num_u32),
    });
    if video.is_none() && audio.is_none() {
        return Err(invalid());
    }
    let duration_ms = format
        .get("duration")
        .and_then(Value::as_str)
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(|d| (d * 1000.0).round() as u64);
    Ok(MediaInfo {
        size_bytes,
        duration_ms,
        container: format
            .get("format_name")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_owned(),
        video,
        audio,
    })
}

pub async fn probe(ffprobe: &Path, path: &Path) -> CoreResult<MediaInfo> {
    let size_bytes = tokio::fs::metadata(path).await?.len();
    let child = super::process::quiet_command(ffprobe)
        .args(ffprobe_args(path))
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = match tokio::time::timeout(PROBE_TIMEOUT, child).await {
        Err(_) => return Err(CoreError::Invalid("Reading the video took too long.".into())),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(CoreError::NotFound(
                "ffprobe was not found. Install ffmpeg or choose its location in Settings.".into(),
            ))
        }
        Ok(Err(e)) => return Err(e.into()),
        Ok(Ok(o)) => o,
    };
    if !output.status.success() {
        tracing::debug!(stderr = %String::from_utf8_lossy(&output.stderr), "ffprobe failed");
        return Err(CoreError::Invalid("This file could not be read as a video.".into()));
    }
    parse_ffprobe(&String::from_utf8_lossy(&output.stdout), size_bytes)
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
        assert_eq!(
            (v.codec.as_str(), v.width, v.height, v.rotation),
            ("h264", 1920, 1080, 0)
        );
        assert!((v.fps.unwrap() - 29.97).abs() < 0.01);
        assert_eq!(v.display_size(), (1920, 1080));
        let a = m.audio.unwrap();
        assert_eq!(
            (a.codec.as_str(), a.channels, a.sample_rate),
            ("aac", Some(2), Some(48_000))
        );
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
        assert_eq!(canonical, dunce::canonicalize(&ok).unwrap());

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

    /// Windows `canonicalize` returns `\\?\C:\...` paths; those must not be
    /// stored, shown, or handed to ffprobe.
    #[cfg(windows)]
    #[test]
    fn validated_paths_have_no_verbatim_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("clip.mp4");
        std::fs::write(&f, b"x").unwrap();
        let p = validate_source_path(f.to_str().unwrap()).unwrap();
        let s = p.to_string_lossy();
        assert!(!s.starts_with(r"\\?\"), "{s}");
        assert_eq!(s.as_bytes().get(1), Some(&b':'), "{s}");
        assert!(p.is_absolute());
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
        let (Some(ffmpeg), Some(ffprobe)) = (real_tool("ffmpeg"), real_tool("ffprobe")) else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("clip.mp4");
        let status = std::process::Command::new(ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x240:rate=25:duration=1",
            ])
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
        let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        let found = std::env::split_paths(&path)
            .map(|d| d.join(&file))
            .find(|p| p.is_file());
        assert!(found.is_some(), "FANOUT_FFMPEG_TEST=1 but {name} is not on PATH");
        found
    }
}
