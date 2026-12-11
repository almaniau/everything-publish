//! YouTube metadata rules and the Shorts check.
//!
//! YouTube has no API flag for Shorts: an upload becomes a Short when it is vertical or square
//! and at most 3 minutes long (YouTube Help, 2024 onward) [L]. Fanout reports which one a
//! video will be; it never blocks a regular upload.

use serde_json::{json, Value};

use crate::jobs::ResolvedMetadata;
use crate::media::probe::MediaInfo;

pub const MAX_TITLE_CHARS: usize = 100;
pub const MAX_DESCRIPTION_BYTES: usize = 5000;
pub const SHORTS_MAX_MS: u64 = 180_000;

/// Problems that would make YouTube reject the upload, as user-facing sentences.
pub fn validate(meta: &ResolvedMetadata, media: &MediaInfo) -> Vec<String> {
    let _ = (meta, media, MAX_TITLE_CHARS, MAX_DESCRIPTION_BYTES);
    todo!("validate")
}

/// Whether YouTube will treat the upload as a Short.
pub fn is_short(media: &MediaInfo) -> bool {
    let _ = (media, SHORTS_MAX_MS);
    todo!("is_short")
}

/// One sentence for the compose screen.
pub fn shorts_note(media: &MediaInfo) -> String {
    let _ = media;
    todo!("shorts_note")
}

/// The `videos.insert` resource (snippet and status) for the upload session.
pub fn upload_body(meta: &ResolvedMetadata) -> Value {
    let _ = (meta, json!(null));
    todo!("upload_body")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::Privacy;
    use crate::media::probe::VideoStream;

    fn media(w: u32, h: u32, rotation: u32, ms: u64) -> MediaInfo {
        MediaInfo {
            size_bytes: 1_000,
            duration_ms: Some(ms),
            container: "mp4".into(),
            video: Some(VideoStream {
                codec: "h264".into(),
                width: w,
                height: h,
                rotation,
                fps: Some(30.0),
            }),
            audio: None,
        }
    }

    fn ok_meta() -> ResolvedMetadata {
        ResolvedMetadata {
            text: "A description #shorts".into(),
            alt: None,
            title: Some("My clip".into()),
            privacy: Some(Privacy::Unlisted),
            made_for_kids: Some(false),
        }
    }

    #[test]
    fn complete_metadata_is_valid() {
        assert!(validate(&ok_meta(), &media(1080, 1920, 0, 30_000)).is_empty());
    }

    #[test]
    fn title_is_required_bounded_and_free_of_angle_brackets() {
        let m = media(1080, 1920, 0, 30_000);
        for bad in [None, Some("   ".to_owned())] {
            let issues = validate(
                &ResolvedMetadata {
                    title: bad,
                    ..ok_meta()
                },
                &m,
            );
            assert!(issues.iter().any(|i| i.contains("title")), "{issues:?}");
        }
        let at_limit = "é".repeat(MAX_TITLE_CHARS);
        assert!(validate(
            &ResolvedMetadata {
                title: Some(at_limit),
                ..ok_meta()
            },
            &m
        )
        .is_empty());
        let over = "é".repeat(MAX_TITLE_CHARS + 1);
        let issues = validate(
            &ResolvedMetadata {
                title: Some(over),
                ..ok_meta()
            },
            &m,
        );
        assert!(issues.iter().any(|i| i.contains("100 characters")), "{issues:?}");
        let issues = validate(
            &ResolvedMetadata {
                title: Some("a <b>".into()),
                ..ok_meta()
            },
            &m,
        );
        assert!(issues.iter().any(|i| i.contains('<')), "{issues:?}");
    }

    #[test]
    fn description_is_limited_in_bytes_not_characters() {
        let m = media(1080, 1920, 0, 30_000);
        let fits = "é".repeat(MAX_DESCRIPTION_BYTES / 2);
        assert!(validate(
            &ResolvedMetadata {
                text: fits,
                ..ok_meta()
            },
            &m
        )
        .is_empty());
        let over = "é".repeat(MAX_DESCRIPTION_BYTES / 2 + 1);
        let issues = validate(
            &ResolvedMetadata {
                text: over,
                ..ok_meta()
            },
            &m,
        );
        assert!(issues.iter().any(|i| i.contains("description")), "{issues:?}");
        let issues = validate(
            &ResolvedMetadata {
                text: "x > y".into(),
                ..ok_meta()
            },
            &m,
        );
        assert!(issues.iter().any(|i| i.contains("description")), "{issues:?}");
    }

    #[test]
    fn privacy_and_made_for_kids_must_be_chosen() {
        let m = media(1080, 1920, 0, 30_000);
        let issues = validate(
            &ResolvedMetadata {
                privacy: None,
                ..ok_meta()
            },
            &m,
        );
        assert!(issues.iter().any(|i| i.contains("who can see")), "{issues:?}");
        let issues = validate(
            &ResolvedMetadata {
                made_for_kids: None,
                ..ok_meta()
            },
            &m,
        );
        assert!(issues.iter().any(|i| i.contains("made for kids")), "{issues:?}");
    }

    #[test]
    fn a_file_without_video_is_rejected() {
        let audio_only = MediaInfo {
            video: None,
            ..media(1, 1, 0, 1)
        };
        assert!(!validate(&ok_meta(), &audio_only).is_empty());
    }

    #[test]
    fn shorts_are_vertical_or_square_and_at_most_three_minutes() {
        assert!(is_short(&media(1080, 1920, 0, 60_000)));
        assert!(is_short(&media(1080, 1080, 0, SHORTS_MAX_MS)));
        assert!(!is_short(&media(1920, 1080, 0, 60_000)));
        assert!(!is_short(&media(1080, 1920, 0, SHORTS_MAX_MS + 1)));
        // Phones often store portrait video as landscape frames plus a rotation flag.
        assert!(is_short(&media(1920, 1080, 90, 60_000)));
        assert!(is_short(&media(1920, 1080, 270, 60_000)));
        assert!(shorts_note(&media(1080, 1920, 0, 60_000)).contains("Short"));
        assert!(shorts_note(&media(1920, 1080, 0, 60_000)).contains("landscape"));
        assert!(shorts_note(&media(1080, 1920, 0, 200_000)).contains("3 minutes"));
    }

    #[test]
    fn upload_body_carries_snippet_and_status() {
        let b = upload_body(&ok_meta());
        assert_eq!(b["snippet"]["title"], "My clip");
        assert_eq!(b["snippet"]["description"], "A description #shorts");
        assert_eq!(b["status"]["privacyStatus"], "unlisted");
        assert_eq!(b["status"]["selfDeclaredMadeForKids"], false);
        let trimmed = upload_body(&ResolvedMetadata {
            title: Some("  padded  ".into()),
            ..ok_meta()
        });
        assert_eq!(trimmed["snippet"]["title"], "padded");
    }
}
