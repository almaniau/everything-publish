//! Post text, hashtag facets, record keys (TIDs), and media checks for Bluesky.

use serde_json::{json, Value};
use unicode_segmentation::UnicodeSegmentation;

use crate::media::probe::MediaInfo;

pub const MAX_GRAPHEMES: usize = 300;
pub const MAX_TEXT_BYTES: usize = 3000;
pub const MAX_ALT_GRAPHEMES: usize = 1000;
pub const MAX_TAG_GRAPHEMES: usize = 64;
/// Seed limits (catalog verified 2026-12-10): 300 MB, 10 minutes.
pub const MAX_VIDEO_BYTES: u64 = 300_000_000;
pub const MAX_DURATION_MS: u64 = 10 * 60 * 1000;

const TID_ALPHABET: &[u8; 32] = b"234567abcdefghijklmnopqrstuvwxyz";

pub fn grapheme_len(s: &str) -> usize {
    s.graphemes(true).count()
}

/// Trim, strip a leading `#`, drop empty, numeric-only, too-long, or whitespace-containing
/// tags, and de-duplicate case-insensitively (first spelling wins).
pub fn normalize_tags(raw: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    raw.iter()
        .map(|t| t.trim().trim_start_matches('#').trim().to_owned())
        .filter(|t| valid_tag(t))
        .filter(|t| seen.insert(t.to_lowercase()))
        .collect()
}

fn valid_tag(t: &str) -> bool {
    !t.is_empty()
        && !t.chars().any(char::is_whitespace)
        && !t.contains('#')
        && !t.chars().all(|c| c.is_ascii_digit())
        && grapheme_len(t) <= MAX_TAG_GRAPHEMES
}

/// Description, then the hashtags on their own line.
pub fn compose_text(description: &str, tags: &[String]) -> String {
    let description = description.trim();
    let tags = normalize_tags(tags)
        .iter()
        .map(|t| format!("#{t}"))
        .collect::<Vec<_>>()
        .join(" ");
    match (description.is_empty(), tags.is_empty()) {
        (_, true) => description.to_owned(),
        (true, false) => tags,
        (false, false) => format!("{description}\n\n{tags}"),
    }
}

fn tag_regex() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    #[allow(clippy::expect_used)]
    RE.get_or_init(|| regex::Regex::new(r"(?:^|\s)(#[^\s#]+)").expect("static regex"))
}

/// `app.bsky.richtext.facet#tag` facets with UTF-8 byte offsets.
pub fn tag_facets(text: &str) -> Vec<Value> {
    tag_regex()
        .captures_iter(text)
        .filter_map(|c| c.get(1))
        .filter_map(|m| {
            let trimmed = m
                .as_str()
                .trim_end_matches(|c: char| ".,;:!?'\")]}\u{2019}".contains(c));
            let tag = &trimmed[1..];
            valid_tag(tag).then(|| {
                json!({
                    "index": { "byteStart": m.start(), "byteEnd": m.start() + trimmed.len() },
                    "features": [{ "$type": "app.bsky.richtext.facet#tag", "tag": tag }]
                })
            })
        })
        .collect()
}

/// Timestamp identifier (13 chars, base32-sortable) from microseconds and a 10-bit clock id.
pub fn tid_from(micros: u64, clock_id: u16) -> String {
    let mut v = ((micros & ((1u64 << 53) - 1)) << 10) | u64::from(clock_id & 0x3FF);
    let mut out = [0u8; 13];
    for slot in out.iter_mut().rev() {
        *slot = TID_ALPHABET[(v & 31) as usize];
        v >>= 5;
    }
    out.iter().map(|&b| char::from(b)).collect()
}

pub fn new_tid() -> String {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    let clock = crate::oauth::random_bytes::<2>();
    tid_from(micros, u16::from_le_bytes(clock))
}

/// Problems that block publishing, as user-facing sentences.
pub fn validate(text: &str, alt: Option<&str>, media: &MediaInfo) -> Vec<String> {
    let mut issues = Vec::new();
    let graphemes = grapheme_len(text);
    if graphemes > MAX_GRAPHEMES {
        issues.push(format!(
            "Bluesky posts can be up to {MAX_GRAPHEMES} characters. This one has {graphemes}."
        ));
    } else if text.len() > MAX_TEXT_BYTES {
        issues.push("The post text is too long for Bluesky.".to_owned());
    }
    if alt.is_some_and(|a| grapheme_len(a) > MAX_ALT_GRAPHEMES) {
        issues.push(format!("Alt text can be up to {MAX_ALT_GRAPHEMES} characters."));
    }
    if media.video.is_none() {
        issues.push("This file has no video track.".to_owned());
    }
    if media.size_bytes > MAX_VIDEO_BYTES {
        issues.push("Bluesky videos can be up to 300 MB.".to_owned());
    }
    match media.duration_ms {
        None => issues.push("Could not determine the video length.".to_owned()),
        Some(d) if d > MAX_DURATION_MS => issues.push("Bluesky videos can be up to 10 minutes long.".to_owned()),
        Some(_) => {}
    }
    issues
}

pub fn build_record(
    text: &str,
    alt: Option<&str>,
    blob: &Value,
    aspect: Option<(u32, u32)>,
    created_at: &str,
) -> Value {
    let mut embed = json!({ "$type": "app.bsky.embed.video", "video": blob });
    if let Some(a) = alt.map(str::trim).filter(|a| !a.is_empty()) {
        embed["alt"] = json!(a);
    }
    if let Some((w, h)) = aspect.filter(|(w, h)| *w > 0 && *h > 0) {
        embed["aspectRatio"] = json!({ "width": w, "height": h });
    }
    let mut record = json!({ "$type": "app.bsky.feed.post", "text": text, "createdAt": created_at, "embed": embed });
    let facets = tag_facets(text);
    if !facets.is_empty() {
        record["facets"] = Value::Array(facets);
    }
    record
}

pub fn post_url(did: &str, rkey: &str) -> String {
    format!("https://bsky.app/profile/{did}/post/{rkey}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::probe::{AudioStream, VideoStream};
    use proptest::prelude::*;

    fn media(size: u64, duration_ms: Option<u64>, video: bool) -> MediaInfo {
        MediaInfo {
            size_bytes: size,
            duration_ms,
            container: "mov,mp4,m4a,3gp,3g2,mj2".into(),
            video: video.then(|| VideoStream {
                codec: "h264".into(),
                width: 1080,
                height: 1920,
                rotation: 0,
                fps: Some(30.0),
            }),
            audio: Some(AudioStream {
                codec: "aac".into(),
                channels: Some(2),
                sample_rate: Some(48_000),
            }),
        }
    }

    #[test]
    fn counts_graphemes_not_bytes_or_chars() {
        assert_eq!(grapheme_len("abc"), 3);
        assert_eq!(grapheme_len("e\u{301}"), 1, "combining accent");
        assert_eq!(grapheme_len("👩‍👩‍👧‍👦"), 1, "ZWJ family");
        assert_eq!(grapheme_len("🇯🇵🇺🇸"), 2, "flags");
        assert_eq!(grapheme_len(""), 0);
    }

    #[test]
    fn tags_are_normalized() {
        let raw: Vec<String> = [
            "#Rust",
            " rust ",
            "",
            "#",
            "123",
            "two words",
            "café",
            &"x".repeat(65),
            "Tauri",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(normalize_tags(&raw), vec!["Rust", "café", "Tauri"]);
    }

    #[test]
    fn composes_description_then_tags() {
        let tags = vec!["rust".to_string(), "video".to_string()];
        assert_eq!(compose_text("  Hello  ", &tags), "Hello\n\n#rust #video");
        assert_eq!(compose_text("", &tags), "#rust #video");
        assert_eq!(compose_text("Only text", &[]), "Only text");
    }

    #[test]
    fn facets_use_utf8_byte_offsets() {
        let text = "Café ☕ #rust and #日本語.";
        let facets = tag_facets(text);
        assert_eq!(facets.len(), 2);
        let first = &facets[0];
        let (s, e) = (
            first["index"]["byteStart"].as_u64().unwrap() as usize,
            first["index"]["byteEnd"].as_u64().unwrap() as usize,
        );
        assert_eq!(&text[s..e], "#rust");
        assert_eq!(first["features"][0]["$type"], "app.bsky.richtext.facet#tag");
        assert_eq!(first["features"][0]["tag"], "rust");
        let second = &facets[1];
        let (s, e) = (
            second["index"]["byteStart"].as_u64().unwrap() as usize,
            second["index"]["byteEnd"].as_u64().unwrap() as usize,
        );
        assert_eq!(&text[s..e], "#日本語", "trailing punctuation excluded");
    }

    #[test]
    fn facets_skip_mid_word_numeric_and_empty_tags() {
        assert!(tag_facets("a#b #123 # #").is_empty());
        assert_eq!(tag_facets("#start").len(), 1);
    }

    #[test]
    fn tid_known_vectors_and_shape() {
        assert_eq!(tid_from(0, 0), "2222222222222");
        assert_eq!(tid_from(0, 1), "2222222222223");
        let t = new_tid();
        assert_eq!(t.len(), 13);
        let first = t.as_bytes()[0];
        assert!(b"234567abcdefghij".contains(&first), "top bit must be zero");
        assert!(t.bytes().all(|b| TID_ALPHABET.contains(&b)));
    }

    proptest! {
        #[test]
        fn tids_sort_like_their_timestamps(a in 0u64..(1u64 << 53), b in 0u64..(1u64 << 53), ca in 0u16..1024, cb in 0u16..1024) {
            let (ta, tb) = (tid_from(a, ca), tid_from(b, cb));
            prop_assert_eq!(ta.len(), 13);
            prop_assert_eq!((a, ca).cmp(&(b, cb)), ta.cmp(&tb));
        }
    }

    #[test]
    fn validation_catches_limits() {
        assert!(validate("ok", None, &media(1_000, Some(5_000), true)).is_empty());
        let issues = validate(
            &"a".repeat(301),
            Some(&"b".repeat(1001)),
            &media(MAX_VIDEO_BYTES + 1, Some(MAX_DURATION_MS + 1), true),
        );
        assert_eq!(issues.len(), 4, "{issues:?}");
        assert!(issues.iter().any(|i| i.contains("300")));
        assert_eq!(validate("ok", None, &media(1, Some(1), false)).len(), 1, "audio-only");
        let multibyte = "😀".repeat(MAX_TEXT_BYTES / 4 + 1);
        assert!(grapheme_len(&multibyte) > MAX_GRAPHEMES);
        assert!(
            !validate("ok", None, &media(1, None, true)).is_empty(),
            "unknown duration is rejected"
        );
    }

    #[test]
    fn builds_video_post_record() {
        let blob = json!({"$type":"blob","ref":{"$link":"bafk"},"mimeType":"video/mp4","size":10});
        let r = build_record(
            "Hi #rust",
            Some("A cat"),
            &blob,
            Some((1080, 1920)),
            "2026-12-10T00:00:00Z",
        );
        assert_eq!(r["$type"], "app.bsky.feed.post");
        assert_eq!(r["text"], "Hi #rust");
        assert_eq!(r["createdAt"], "2026-12-10T00:00:00Z");
        assert_eq!(r["facets"].as_array().unwrap().len(), 1);
        assert_eq!(r["embed"]["$type"], "app.bsky.embed.video");
        assert_eq!(r["embed"]["video"], blob);
        assert_eq!(r["embed"]["alt"], "A cat");
        assert_eq!(r["embed"]["aspectRatio"], json!({"width":1080,"height":1920}));
        let bare = build_record("x", None, &blob, None, "t");
        assert!(bare.get("facets").is_none());
        assert!(bare["embed"].get("alt").is_none());
        assert!(bare["embed"].get("aspectRatio").is_none());
    }

    #[test]
    fn post_url_points_at_bsky_app() {
        assert_eq!(
            post_url("did:plc:abc", "3kabc"),
            "https://bsky.app/profile/did:plc:abc/post/3kabc"
        );
    }
}
