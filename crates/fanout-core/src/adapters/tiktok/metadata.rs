//! What Fanout checks before sending a video to the TikTok inbox. TikTok drafts carry no
//! caption: the user pastes it in the TikTok app, so the caption limit is checked here.

use crate::jobs::ResolvedMetadata;
use crate::media::probe::MediaInfo;

/// Longest video Fanout sends (10 minutes).
pub const MAX_MS: u64 = 10 * 60 * 1000;
/// Largest file TikTok accepts (4 GB).
pub const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// TikTok counts caption length in UTF-16 code units.
pub const MAX_CAPTION_CHARS: usize = 2_200;

/// Problems with this video for TikTok, as user-facing sentences.
pub fn validate(meta: &ResolvedMetadata, media: &MediaInfo) -> Vec<String> {
    let mut issues = Vec::new();
    if media.video.is_none() {
        issues.push("This file has no video track TikTok can use.".to_owned());
    }
    if media.duration_ms.is_some_and(|ms| ms > MAX_MS) {
        issues.push("TikTok videos sent from Fanout can be at most 10 minutes long.".to_owned());
    }
    if media.size_bytes > MAX_BYTES {
        issues.push("TikTok accepts video files up to 4 GB.".to_owned());
    }
    if meta.text.encode_utf16().count() > MAX_CAPTION_CHARS {
        issues.push("TikTok captions can be at most 2,200 characters.".to_owned());
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::ResolvedMetadata;
    use crate::media::probe::{MediaInfo, VideoStream};

    fn media(size: u64, ms: Option<u64>) -> MediaInfo {
        MediaInfo {
            size_bytes: size,
            duration_ms: ms,
            container: "mp4".into(),
            video: Some(VideoStream {
                codec: "h264".into(),
                width: 1080,
                height: 1920,
                rotation: 0,
                fps: Some(30.0),
            }),
            audio: None,
        }
    }

    #[test]
    fn length_and_size_limits() {
        let meta = ResolvedMetadata::default();
        assert!(validate(&meta, &media(10_000_000, Some(30_000))).is_empty());
        assert!(validate(&meta, &media(10_000_000, Some(MAX_MS))).is_empty());
        let long = validate(&meta, &media(10_000_000, Some(MAX_MS + 1)));
        assert!(long.iter().any(|i| i.contains("10 minutes")), "{long:?}");
        let big = validate(&meta, &media(MAX_BYTES + 1, Some(30_000)));
        assert!(big.iter().any(|i| i.contains("4 GB")), "{big:?}");
        let no_video = MediaInfo {
            video: None,
            ..media(1_000, Some(30_000))
        };
        assert!(!validate(&meta, &no_video).is_empty());
        let caption = ResolvedMetadata {
            text: "x".repeat(MAX_CAPTION_CHARS + 1),
            ..ResolvedMetadata::default()
        };
        let c = validate(&caption, &media(10_000_000, Some(30_000)));
        assert!(c.iter().any(|i| i.contains("2,200")), "{c:?}");
    }
}
