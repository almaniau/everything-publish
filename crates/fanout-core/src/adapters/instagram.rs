//! Instagram through Assisted Manual mode: Fanout checks the caption and video, the user posts
//! on instagram.com, then marks the job posted.

use url::Url;

use crate::jobs::ResolvedMetadata;
use crate::media::probe::MediaInfo;
use crate::{CoreError, CoreResult};

pub const MAX_CAPTION_CHARS: usize = 2_200;
pub const MAX_HASHTAGS: usize = 30;
pub const MAX_MENTIONS: usize = 20;
pub const MIN_MS: u64 = 3_000;
pub const MAX_MS: u64 = 15 * 60 * 1_000;
/// 300 MB (sources conflict between 100 MB, 300 MB, and 1 GB; the strictest common value).
pub const MAX_BYTES: u64 = 300 * 1024 * 1024;
const MAX_USERNAME: usize = 30;
const HOST: &str = "www.instagram.com";

fn count_tagged(text: &str, mark: char) -> usize {
    text.split_whitespace()
        .filter(|w| w.starts_with(mark) && w.chars().count() > 1)
        .count()
}

/// Instagram's caption and Reels rules, as user-facing sentences.
pub fn validate(meta: &ResolvedMetadata, media: &MediaInfo) -> Vec<String> {
    let mut issues = Vec::new();
    let caption = &meta.text;
    if caption.chars().count() > MAX_CAPTION_CHARS {
        issues.push(format!(
            "The Instagram caption is longer than {MAX_CAPTION_CHARS} characters."
        ));
    }
    if count_tagged(caption, '#') > MAX_HASHTAGS {
        issues.push(format!(
            "Instagram allows at most {MAX_HASHTAGS} hashtags in a caption."
        ));
    }
    if count_tagged(caption, '@') > MAX_MENTIONS {
        issues.push(format!(
            "Instagram allows at most {MAX_MENTIONS} mentions in a caption."
        ));
    }
    if media.video.is_none() {
        issues.push("The file has no video stream, so it cannot be an Instagram Reel.".into());
    }
    if media.duration_ms.is_some_and(|ms| !(MIN_MS..=MAX_MS).contains(&ms)) {
        issues.push("Instagram Reels must be 3 seconds to 15 minutes long.".into());
    }
    if media.size_bytes > MAX_BYTES {
        issues.push(format!(
            "The file is larger than Instagram's {} MB limit for Reels.",
            MAX_BYTES / (1024 * 1024)
        ));
    }
    issues
}

/// An Instagram username as typed, without a leading `@`: letters, digits, `.` and `_`, at
/// most 30 characters.
pub fn username(raw: &str) -> CoreResult<String> {
    let name = raw.trim().trim_start_matches('@');
    let valid = !name.is_empty()
        && name.chars().count() <= MAX_USERNAME
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
    if valid {
        Ok(name.to_owned())
    } else {
        Err(CoreError::Invalid(
            "Enter your Instagram username: letters, numbers, periods, and underscores, up to 30 characters.".into(),
        ))
    }
}

/// The link to record for a post the user made: the reel or post link they pasted, or their
/// profile when they pasted none.
pub fn posted_url(username: &str, pasted: Option<&str>) -> CoreResult<String> {
    let Some(raw) = pasted.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(format!("https://{HOST}/{username}/"));
    };
    Url::parse(raw)
        .ok()
        .filter(|u| {
            u.scheme() == "https"
                && u.port().is_none()
                && u.host_str() == Some(HOST)
                && (u.path().starts_with("/reel/") || u.path().starts_with("/p/"))
        })
        .map(|u| u.to_string())
        .ok_or_else(|| {
            CoreError::Invalid(
                "Paste the link of the Instagram post or reel (https://www.instagram.com/reel/...), or leave it empty."
                    .into(),
            )
        })
}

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
