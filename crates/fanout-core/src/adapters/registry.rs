//! Which platforms can publish, and the per-platform rules the app checks before a job is
//! created. The runner dispatches on the same `PlatformId`.

use crate::jobs::ResolvedMetadata;
use crate::media::probe::MediaInfo;
use crate::platform::PlatformId;

/// Platforms with a working publish path in this build.
pub fn can_publish(platform: PlatformId) -> bool {
    let _ = platform;
    todo!("can_publish")
}

/// Problems with this metadata and file for `platform`, as user-facing sentences.
pub fn validate(platform: PlatformId, meta: &ResolvedMetadata, media: &MediaInfo) -> Vec<String> {
    let _ = (platform, meta, media);
    todo!("validate")
}

/// Hosts the app may open as a post link for `platform` (https only, no port).
pub fn post_hosts(platform: PlatformId) -> &'static [&'static str] {
    let _ = platform;
    todo!("post_hosts")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::Privacy;
    use crate::media::probe::VideoStream;

    fn media() -> MediaInfo {
        MediaInfo {
            size_bytes: 1_000,
            duration_ms: Some(20_000),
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
    fn bluesky_and_youtube_publish_others_do_not_yet() {
        assert!(can_publish(PlatformId::Bluesky));
        assert!(can_publish(PlatformId::Youtube));
        for p in [
            PlatformId::Instagram,
            PlatformId::FacebookPage,
            PlatformId::Tiktok,
            PlatformId::Linkedin,
            PlatformId::Mastodon,
            PlatformId::X,
        ] {
            assert!(!can_publish(p), "{p:?}");
            assert!(!validate(p, &ResolvedMetadata::default(), &media()).is_empty());
        }
    }

    #[test]
    fn each_platform_applies_its_own_rules() {
        let meta = ResolvedMetadata {
            text: "Hello".into(),
            ..ResolvedMetadata::default()
        };
        assert!(validate(PlatformId::Bluesky, &meta, &media()).is_empty());
        let yt = validate(PlatformId::Youtube, &meta, &media());
        assert!(yt.iter().any(|i| i.contains("title")), "{yt:?}");
        let full = ResolvedMetadata {
            title: Some("T".into()),
            privacy: Some(Privacy::Public),
            made_for_kids: Some(false),
            ..meta
        };
        assert!(validate(PlatformId::Youtube, &full, &media()).is_empty());
        let long_text = ResolvedMetadata {
            text: "x".repeat(301),
            ..full
        };
        assert!(!validate(PlatformId::Bluesky, &long_text, &media()).is_empty());
        assert!(validate(PlatformId::Youtube, &long_text, &media()).is_empty());
    }

    #[test]
    fn post_links_are_limited_to_each_platforms_own_host() {
        assert_eq!(post_hosts(PlatformId::Bluesky), ["bsky.app"]);
        assert_eq!(post_hosts(PlatformId::Youtube), ["www.youtube.com"]);
        assert!(post_hosts(PlatformId::X).is_empty());
    }
}
