//! What Fanout checks before sending a video to the TikTok inbox.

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
