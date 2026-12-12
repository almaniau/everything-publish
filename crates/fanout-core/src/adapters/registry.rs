//! Which platforms can publish, and the per-platform rules the app checks before a job is
//! created. The runner dispatches on the same `PlatformId`.

use super::{bluesky, instagram, tiktok, youtube};
use crate::jobs::ResolvedMetadata;
use crate::media::probe::MediaInfo;
use crate::platform::PlatformId;

/// Platforms with a working publish path in this build (automatic or Assisted Manual).
pub fn can_publish(platform: PlatformId) -> bool {
    matches!(
        platform,
        PlatformId::Bluesky | PlatformId::Youtube | PlatformId::Instagram | PlatformId::Tiktok
    )
}

/// Jobs the user posts themselves: the runner leaves them pending until marked posted.
pub fn is_manual(platform: PlatformId) -> bool {
    platform.is_manual_only()
}

/// Problems with this metadata and file for `platform`, as user-facing sentences.
pub fn validate(platform: PlatformId, meta: &ResolvedMetadata, media: &MediaInfo) -> Vec<String> {
    match platform {
        PlatformId::Bluesky => bluesky::post::validate(&meta.text, meta.alt.as_deref(), media),
        PlatformId::Youtube => youtube::metadata::validate(meta, media),
        PlatformId::Instagram => instagram::validate(meta, media),
        PlatformId::Tiktok => tiktok::metadata::validate(meta, media),
        other => vec![format!("Publishing to {} is not available yet.", other.as_str())],
    }
}

/// Hosts the app may open as a post link for `platform` (https only, no port).
pub fn post_hosts(platform: PlatformId) -> &'static [&'static str] {
    match platform {
        PlatformId::Bluesky => &["bsky.app"],
        PlatformId::Youtube => &["www.youtube.com"],
        PlatformId::Instagram => &["www.instagram.com"],
        PlatformId::Tiktok => &["www.tiktok.com"],
        _ => &[],
    }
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
    fn bluesky_youtube_instagram_and_tiktok_publish_others_do_not() {
        for p in [
            PlatformId::Bluesky,
            PlatformId::Youtube,
            PlatformId::Instagram,
            PlatformId::Tiktok,
        ] {
            assert!(can_publish(p), "{p:?}");
        }
        for p in [
            PlatformId::FacebookPage,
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
        assert!(validate(PlatformId::Instagram, &long_text, &media()).is_empty());
        let caption = ResolvedMetadata {
            text: "x".repeat(2_201),
            ..ResolvedMetadata::default()
        };
        assert!(!validate(PlatformId::Instagram, &caption, &media()).is_empty());
        assert!(!validate(PlatformId::Tiktok, &caption, &media()).is_empty());
        assert!(validate(PlatformId::Tiktok, &ResolvedMetadata::default(), &media()).is_empty());
    }

    #[test]
    fn instagram_is_posted_by_the_user() {
        assert!(is_manual(PlatformId::Instagram));
        assert!(!is_manual(PlatformId::Bluesky) && !is_manual(PlatformId::Youtube));
    }

    #[test]
    fn post_links_are_limited_to_each_platforms_own_host() {
        assert_eq!(post_hosts(PlatformId::Bluesky), ["bsky.app"]);
        assert_eq!(post_hosts(PlatformId::Youtube), ["www.youtube.com"]);
        assert_eq!(post_hosts(PlatformId::Instagram), ["www.instagram.com"]);
        assert_eq!(post_hosts(PlatformId::Tiktok), ["www.tiktok.com"]);
        assert!(post_hosts(PlatformId::FacebookPage).is_empty());
        assert!(post_hosts(PlatformId::X).is_empty());
    }
}
