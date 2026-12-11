//! Facebook Page video. Vertical 9:16 clips of 3 to 90 seconds go up as Page Reels
//! (`/{page}/video_reels`); anything else as a Page video (`/{page}/videos`). Both use the
//! same three steps: `upload_phase=start` (the video id is saved before any bytes are sent),
//! the file to `rupload.facebook.com/video-upload/<v>/{video}`, then `upload_phase=finish`.
//!
//! On resume after the upload, the video's `publishing_phase` is checked first, so a crash
//! after `finish` never posts twice.

use std::path::Path;

use reqwest::Client;
use serde::{Deserialize, Serialize};

use serde_json::Value;

use super::{graph_get, graph_post, rupload, save, Endpoints, Progress, GRAPH_VERSION};
use crate::adapters::{Phase, PublishError};
use crate::jobs::ResolvedMetadata;
use crate::media::probe::MediaInfo;
use crate::secrets::SecretString;

pub const REEL_MIN_MS: u64 = 3_000;
pub const REEL_MAX_MS: u64 = 90_000;
/// Facebook's post text limit.
pub const MAX_DESCRIPTION_CHARS: usize = 63_206;
/// Page videos: 240 minutes, 10 GB.
pub const MAX_MS: u64 = 240 * 60 * 1_000;
pub const MAX_BYTES: u64 = 10 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Reel,
    Video,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub video_id: Option<String>,
    pub kind: Option<Kind>,
    #[serde(default)]
    pub uploaded: bool,
    #[serde(default)]
    pub published: bool,
}

pub struct Input<'a> {
    pub page_id: &'a str,
    pub path: &'a Path,
    pub description: &'a str,
    pub title: Option<&'a str>,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub video_id: String,
    pub url: String,
}

/// Reel when vertical 9:16 (rotation-aware), at least 540x960, and 3 to 90 seconds.
pub fn kind_for(media: &MediaInfo) -> Kind {
    let Some(v) = &media.video else { return Kind::Video };
    let (w, h) = if v.rotation % 180 == 90 {
        (v.height, v.width)
    } else {
        (v.width, v.height)
    };
    let nine_sixteen = w > 0 && (f64::from(h) / f64::from(w) - 16.0 / 9.0).abs() < 0.02;
    let big_enough = w >= 540 && h >= 960;
    let length_ok = media
        .duration_ms
        .is_some_and(|ms| (REEL_MIN_MS..=REEL_MAX_MS).contains(&ms));
    if nine_sixteen && big_enough && length_ok {
        Kind::Reel
    } else {
        Kind::Video
    }
}

/// One sentence for Compose: Reel or Page video, and why.
pub fn kind_note(media: &MediaInfo) -> &'static str {
    match kind_for(media) {
        Kind::Reel => "This will be a Facebook Reel.",
        Kind::Video => "This will be a Facebook Page video: Reels must be vertical 9:16 and 3 to 90 seconds long.",
    }
}

pub fn validate(meta: &ResolvedMetadata, media: &MediaInfo) -> Vec<String> {
    let mut issues = Vec::new();
    if meta.text.chars().count() > MAX_DESCRIPTION_CHARS {
        issues.push(format!(
            "The Facebook post text is longer than {MAX_DESCRIPTION_CHARS} characters."
        ));
    }
    if media.video.is_none() {
        issues.push("The file has no video stream, so it cannot be posted as a Facebook video.".into());
    }
    if media.duration_ms.is_some_and(|ms| ms > MAX_MS) {
        issues.push("Facebook Page videos can be at most 240 minutes long.".into());
    }
    if media.size_bytes > MAX_BYTES {
        issues.push("The file is larger than Facebook's 10 GB limit.".into());
    }
    issues
}

fn url_for(kind: Kind, page_id: &str, video_id: &str) -> String {
    match kind {
        Kind::Reel => format!("https://www.facebook.com/reel/{video_id}"),
        Kind::Video => format!("https://www.facebook.com/{page_id}/videos/{video_id}"),
    }
}

/// Whether `finish` already went through (checked only when resuming after the upload).
async fn already_published(
    http: &Client,
    endpoints: &Endpoints,
    token: &SecretString,
    video_id: &str,
) -> Result<bool, PublishError> {
    let body = graph_get(http, endpoints, video_id, &[("fields", "status")], token).await?;
    Ok(body.pointer("/status/publishing_phase/status").and_then(Value::as_str) == Some("complete"))
}

pub async fn publish(
    http: &Client,
    endpoints: &Endpoints,
    token: &SecretString,
    input: &Input<'_>,
    checkpoint: Checkpoint,
    sink: &mut dyn Progress,
) -> Result<Published, PublishError> {
    let mut cp = checkpoint;
    let kind = cp.kind.unwrap_or(input.kind);
    if let (true, Some(id)) = (cp.published, cp.video_id.clone()) {
        return Ok(Published {
            url: url_for(kind, input.page_id, &id),
            video_id: id,
        });
    }
    let edge = match kind {
        Kind::Reel => format!("{}/video_reels", input.page_id),
        Kind::Video => format!("{}/videos", input.page_id),
    };
    let resumed_after_upload = cp.uploaded && cp.video_id.is_some();

    let id = match cp.video_id.clone() {
        Some(id) => id,
        None => {
            let body = graph_post(http, endpoints, &edge, &[("upload_phase", "start")], token).await?;
            let id = body
                .get("video_id")
                .and_then(Value::as_str)
                .ok_or_else(|| PublishError::Transient("Facebook did not return a video id".into()))?
                .to_owned();
            cp = Checkpoint {
                video_id: Some(id.clone()),
                kind: Some(kind),
                uploaded: false,
                published: false,
            };
            save(sink, Phase::Uploading, &cp)?;
            sink.progress(10);
            id
        }
    };

    if !cp.uploaded {
        rupload(
            http,
            endpoints,
            &format!("video-upload/{GRAPH_VERSION}/{id}"),
            token,
            input.path,
        )
        .await?;
        cp.uploaded = true;
        save(sink, Phase::RemoteProcessing, &cp)?;
        sink.progress(70);
    }

    if !(resumed_after_upload && already_published(http, endpoints, token, &id).await?) {
        let mut form = vec![
            ("upload_phase", "finish"),
            ("video_id", id.as_str()),
            ("description", input.description),
        ];
        match kind {
            Kind::Reel => form.push(("video_state", "PUBLISHED")),
            Kind::Video => {
                form.push(("published", "true"));
                if let Some(title) = input.title.filter(|t| !t.trim().is_empty()) {
                    form.push(("title", title));
                }
            }
        }
        let body = graph_post(http, endpoints, &edge, &form, token).await?;
        if body.get("success").and_then(Value::as_bool) == Some(false) {
            return Err(PublishError::Transient(
                "Facebook did not confirm the post. Retry.".into(),
            ));
        }
    }
    cp.published = true;
    save(sink, Phase::Publishing, &cp)?;
    sink.progress(100);
    Ok(Published {
        url: url_for(kind, input.page_id, &id),
        video_id: id,
    })
}

#[cfg(test)]
mod tests {
    use super::super::testing::{clip, media, Sink};
    use super::super::GRAPH_VERSION;
    use super::*;
    use crate::oauth::http::client as http_client;
    use serde_json::json;
    use wiremock::matchers::{body_string_contains, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    struct Fx {
        server: MockServer,
        endpoints: Endpoints,
        _dir: tempfile::TempDir,
        file: std::path::PathBuf,
    }

    async fn fx() -> Fx {
        let server = MockServer::start().await;
        let endpoints = Endpoints::local(&server.uri());
        let (dir, file) = clip();
        Fx {
            server,
            endpoints,
            _dir: dir,
            file,
        }
    }

    async fn run(f: &Fx, kind: Kind, cp: Checkpoint, sink: &mut Sink) -> Result<Published, PublishError> {
        let input = Input {
            page_id: "P1",
            path: &f.file,
            description: "Hello page",
            title: Some("My clip"),
            kind,
        };
        publish(
            &http_client(),
            &f.endpoints,
            &SecretString::new("page-1"),
            &input,
            cp,
            sink,
        )
        .await
    }

    async fn mount_flow(f: &Fx, edge: &str, finish_marker: &str, finish_expect: u64) {
        Mock::given(method("POST"))
            .and(path(format!("/graph/P1/{edge}")))
            .and(header("authorization", "Bearer page-1"))
            .and(body_string_contains("upload_phase=start"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "video_id": "V1", "upload_url": "https://rupload.facebook.com/video-upload/v26.0/V1"
            })))
            .mount(&f.server)
            .await;
        Mock::given(method("POST"))
            .and(path(format!("/rupload/video-upload/{GRAPH_VERSION}/V1")))
            .and(header("authorization", "OAuth page-1"))
            .and(header("offset", "0"))
            .and(header("file_size", "256"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"success": true})))
            .mount(&f.server)
            .await;
        Mock::given(method("POST"))
            .and(path(format!("/graph/P1/{edge}")))
            .and(body_string_contains("upload_phase=finish"))
            .and(body_string_contains("video_id=V1"))
            .and(body_string_contains("description=Hello+page"))
            .and(body_string_contains(finish_marker))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"success": true})))
            .expect(finish_expect)
            .mount(&f.server)
            .await;
    }

    #[tokio::test]
    async fn a_vertical_clip_goes_up_as_a_page_reel() {
        let f = fx().await;
        mount_flow(&f, "video_reels", "video_state=PUBLISHED", 1).await;
        let mut sink = Sink::default();
        let out = run(&f, Kind::Reel, Checkpoint::default(), &mut sink).await.unwrap();
        assert_eq!(out.video_id, "V1");
        assert_eq!(out.url, "https://www.facebook.com/reel/V1");
        let first: Checkpoint = serde_json::from_value(sink.saved[0].1.clone()).unwrap();
        assert_eq!(first.video_id.as_deref(), Some("V1"));
        assert_eq!(first.kind, Some(Kind::Reel));
        assert!(!first.uploaded, "the video id is saved before any bytes are sent");
    }

    #[tokio::test]
    async fn other_clips_go_up_as_a_page_video_with_a_title() {
        let f = fx().await;
        mount_flow(&f, "videos", "title=My+clip", 1).await;
        let out = run(&f, Kind::Video, Checkpoint::default(), &mut Sink::default())
            .await
            .unwrap();
        assert_eq!(out.url, "https://www.facebook.com/P1/videos/V1");
    }

    #[tokio::test]
    async fn a_resumed_upload_that_already_published_is_not_finished_twice() {
        let f = fx().await;
        mount_flow(&f, "video_reels", "video_state=PUBLISHED", 0).await;
        Mock::given(method("GET"))
            .and(path("/graph/V1"))
            .and(query_param("fields", "status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": {"video_status": "ready", "publishing_phase": {"status": "complete"}}
            })))
            .mount(&f.server)
            .await;
        let cp = Checkpoint {
            video_id: Some("V1".into()),
            kind: Some(Kind::Reel),
            uploaded: true,
            published: false,
        };
        let out = run(&f, Kind::Reel, cp, &mut Sink::default()).await.unwrap();
        assert_eq!(out.url, "https://www.facebook.com/reel/V1");
    }

    #[tokio::test]
    async fn a_resumed_upload_not_yet_published_is_finished_with_the_saved_kind() {
        let f = fx().await;
        mount_flow(&f, "video_reels", "video_state=PUBLISHED", 1).await;
        Mock::given(method("GET"))
            .and(path("/graph/V1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": {"video_status": "upload_complete", "publishing_phase": {"status": "not_started"}}
            })))
            .mount(&f.server)
            .await;
        let cp = Checkpoint {
            video_id: Some("V1".into()),
            kind: Some(Kind::Reel),
            uploaded: true,
            published: false,
        };
        // The saved kind wins over the requested one, so the session's edge stays consistent.
        let out = run(&f, Kind::Video, cp, &mut Sink::default()).await.unwrap();
        assert_eq!(out.url, "https://www.facebook.com/reel/V1");
    }

    #[tokio::test]
    async fn a_finished_job_returns_without_network() {
        let f = fx().await;
        let cp = Checkpoint {
            video_id: Some("V1".into()),
            kind: Some(Kind::Video),
            uploaded: true,
            published: true,
        };
        let out = run(&f, Kind::Video, cp, &mut Sink::default()).await.unwrap();
        assert_eq!(out.url, "https://www.facebook.com/P1/videos/V1");
        assert!(f.server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn graph_rejections_surface_metas_reason() {
        let f = fx().await;
        Mock::given(method("POST"))
            .and(path("/graph/P1/video_reels"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": {
                "message": "Reels must be 9:16.", "type": "OAuthException", "code": 100
            }})))
            .mount(&f.server)
            .await;
        match run(&f, Kind::Reel, Checkpoint::default(), &mut Sink::default()).await {
            Err(PublishError::Validation(m)) => assert!(m.contains("9:16"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reels_are_vertical_9_16_and_3_to_90_seconds() {
        assert_eq!(kind_for(&media(1080, 1920, 0, 30_000)), Kind::Reel);
        assert_eq!(
            kind_for(&media(1920, 1080, 90, 30_000)),
            Kind::Reel,
            "rotated phone clip"
        );
        assert_eq!(kind_for(&media(1080, 1920, 0, REEL_MAX_MS + 1)), Kind::Video);
        assert_eq!(kind_for(&media(1080, 1920, 0, REEL_MIN_MS - 1)), Kind::Video);
        assert_eq!(
            kind_for(&media(1080, 1080, 0, 30_000)),
            Kind::Video,
            "square is not 9:16"
        );
        assert_eq!(kind_for(&media(360, 640, 0, 30_000)), Kind::Video, "below 540x960");
        assert_eq!(kind_for(&media(1920, 1080, 0, 30_000)), Kind::Video);
        assert!(kind_note(&media(1080, 1920, 0, 30_000)).contains("Reel"));
        assert!(kind_note(&media(1920, 1080, 0, 30_000)).contains("Page video"));
    }

    #[test]
    fn page_video_limits() {
        let ok = media(1920, 1080, 0, 30_000);
        let meta = ResolvedMetadata::default();
        assert!(validate(&meta, &ok).is_empty());
        let long = ResolvedMetadata {
            text: "x".repeat(MAX_DESCRIPTION_CHARS + 1),
            ..Default::default()
        };
        assert!(!validate(&long, &ok).is_empty());
        assert!(!validate(&meta, &media(1920, 1080, 0, MAX_MS + 1)).is_empty());
        let audio_only = MediaInfo { video: None, ..ok };
        assert!(!validate(&meta, &audio_only).is_empty());
    }
}
