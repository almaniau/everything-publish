//! Instagram through Assisted Manual mode: Fanout checks the caption and video, the user posts
//! on instagram.com, then marks the job posted.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::ResolvedMetadata;
    use crate::media::probe::{MediaInfo, VideoStream};

    fn media(ms: u64) -> MediaInfo {
        MediaInfo {
            size_bytes: 1_000,
            duration_ms: Some(ms),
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

    fn meta_with(text: &str) -> ResolvedMetadata {
        ResolvedMetadata {
            text: text.into(),
            ..ResolvedMetadata::default()
        }
    }

    #[test]
    fn caption_and_video_limits() {
        let ok = media(20_000);
        assert!(validate(&meta_with("Hello #reels @friend"), &ok).is_empty());
        assert!(!validate(&meta_with(&"x".repeat(MAX_CAPTION_CHARS + 1)), &ok).is_empty());
        let tags: String = (0..=MAX_HASHTAGS).map(|i| format!("#t{i} ")).collect();
        assert!(validate(&meta_with(&tags), &ok)[0].contains("hashtags"));
        let mentions: String = (0..=MAX_MENTIONS).map(|i| format!("@u{i} ")).collect();
        assert!(validate(&meta_with(&mentions), &ok)[0].contains("mentions"));
        assert!(!validate(&meta_with(""), &media(MIN_MS - 1)).is_empty());
        assert!(!validate(&meta_with(""), &media(MAX_MS + 1)).is_empty());
        let big = MediaInfo {
            size_bytes: MAX_BYTES + 1,
            ..ok.clone()
        };
        assert!(validate(&meta_with(""), &big)[0].contains("MB"));
        let audio_only = MediaInfo { video: None, ..ok };
        assert!(!validate(&meta_with(""), &audio_only).is_empty());
    }

    #[test]
    fn usernames_are_trimmed_and_checked() {
        assert_eq!(username(" @me.reels_1 ").unwrap(), "me.reels_1");
        for bad in ["", "@", "has space", "x".repeat(31).as_str(), "emoji😀", "a/b"] {
            assert!(username(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_posted_link_must_be_an_instagram_post_or_reel() {
        assert_eq!(
            posted_url("me.reels", Some(" https://www.instagram.com/reel/ABC123/?igsh=x ")).unwrap(),
            "https://www.instagram.com/reel/ABC123/?igsh=x"
        );
        assert_eq!(
            posted_url("me.reels", Some("https://www.instagram.com/p/XYZ/")).unwrap(),
            "https://www.instagram.com/p/XYZ/"
        );
        assert_eq!(
            posted_url("me.reels", None).unwrap(),
            "https://www.instagram.com/me.reels/"
        );
        assert_eq!(
            posted_url("me.reels", Some("  ")).unwrap(),
            "https://www.instagram.com/me.reels/"
        );
        for bad in [
            "http://www.instagram.com/reel/A/",
            "https://evil.example/reel/A/",
            "https://www.instagram.com.evil.example/reel/A/",
            "https://www.instagram.com/me.reels/",
            "https://www.instagram.com:8443/reel/A/",
            "not a url",
        ] {
            assert!(posted_url("me.reels", Some(bad)).is_err(), "{bad}");
        }
    }
}
