//! Instagram Reels for a Business or Creator account linked to a Facebook Page.
//!
//! 1. `content_publishing_limit`: refuse early when the 24-hour API post limit is used up.
//! 2. `POST /{ig-user}/media` with `media_type=REELS`, `upload_type=resumable`: a container.
//!    Its id is saved before any bytes are sent.
//! 3. `POST rupload.facebook.com/ig-api-upload/<v>/{container}`: the file itself.
//! 4. Poll the container's `status_code` until `FINISHED`.
//! 5. `POST /{ig-user}/media_publish`, then read the `permalink`.
//!
//! A container already `PUBLISHED` (a crash after step 5) is reported as published and never
//! posted again.

use std::path::Path;

use reqwest::Client;
use serde::{Deserialize, Serialize};

use serde_json::Value;

use super::{graph_get, graph_post, rupload, save, Endpoints, Progress, GRAPH_VERSION};
use crate::adapters::bluesky::publish::PollPolicy;
use crate::adapters::{Phase, PublishError};
use crate::jobs::ResolvedMetadata;
use crate::media::probe::MediaInfo;
use crate::secrets::SecretString;

pub const MAX_CAPTION_CHARS: usize = 2_200;
pub const MAX_HASHTAGS: usize = 30;
pub const MAX_MENTIONS: usize = 20;
pub const MIN_MS: u64 = 3_000;
pub const MAX_MS: u64 = 15 * 60 * 1_000;
/// 300 MB (sources conflict between 100 MB, 300 MB, and 1 GB; the strictest common value).
pub const MAX_BYTES: u64 = 300 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub container_id: Option<String>,
    #[serde(default)]
    pub uploaded: bool,
    pub media_id: Option<String>,
}

pub struct Input<'a> {
    pub ig_user_id: &'a str,
    pub username: &'a str,
    pub path: &'a Path,
    pub caption: &'a str,
    pub share_to_feed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub media_id: String,
    pub url: String,
}

fn count_tagged(text: &str, mark: char) -> usize {
    text.split_whitespace()
        .filter(|w| w.starts_with(mark) && w.chars().count() > 1)
        .count()
}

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

fn profile_url(username: &str) -> String {
    format!("https://www.instagram.com/{username}/")
}

async fn check_limit(http: &Client, endpoints: &Endpoints, token: &SecretString, ig: &str) -> Result<(), PublishError> {
    let path = format!("{ig}/content_publishing_limit");
    match graph_get(http, endpoints, &path, &[("fields", "quota_usage,config")], token).await {
        Ok(body) => {
            let usage = body.pointer("/data/0/quota_usage").and_then(Value::as_u64);
            let total = body.pointer("/data/0/config/quota_total").and_then(Value::as_u64);
            match (usage, total) {
                (Some(u), Some(t)) if u >= t => Err(PublishError::QuotaExhausted(format!(
                    "Instagram's limit of {t} API posts in 24 hours is used up. Retry once the oldest of those posts is a day old."
                ))),
                _ => Ok(()),
            }
        }
        Err(PublishError::NeedsReauth) => Err(PublishError::NeedsReauth),
        // The limit is advisory; publishing reports the real error if there is one.
        Err(e) => {
            tracing::warn!(error = %e, "could not read Instagram's publishing limit");
            Ok(())
        }
    }
}

/// `(status_code, status)` of a container.
async fn container_status(
    http: &Client,
    endpoints: &Endpoints,
    token: &SecretString,
    id: &str,
) -> Result<(String, String), PublishError> {
    let body = graph_get(http, endpoints, id, &[("fields", "status_code,status")], token).await?;
    let text = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    Ok((text("status_code"), text("status")))
}

async fn permalink(
    http: &Client,
    endpoints: &Endpoints,
    token: &SecretString,
    media_id: &str,
    username: &str,
) -> String {
    match graph_get(http, endpoints, media_id, &[("fields", "permalink")], token).await {
        Ok(body) => body
            .get("permalink")
            .and_then(Value::as_str)
            .map_or_else(|| profile_url(username), str::to_owned),
        Err(_) => profile_url(username),
    }
}

pub async fn publish(
    http: &Client,
    endpoints: &Endpoints,
    token: &SecretString,
    input: &Input<'_>,
    checkpoint: Checkpoint,
    poll: &PollPolicy,
    sink: &mut dyn Progress,
) -> Result<Published, PublishError> {
    let mut cp = checkpoint;
    if let Some(media_id) = cp.media_id.clone() {
        let url = permalink(http, endpoints, token, &media_id, input.username).await;
        return Ok(Published { media_id, url });
    }
    let mut finished = false;
    if let Some(id) = cp.container_id.clone() {
        match container_status(http, endpoints, token, &id).await {
            Ok((code, status)) => match code.as_str() {
                "PUBLISHED" => {
                    return Ok(Published {
                        media_id: id,
                        url: profile_url(input.username),
                    })
                }
                "ERROR" => return Err(PublishError::RemoteProcessingFailed(status)),
                "EXPIRED" => cp = Checkpoint::default(),
                "FINISHED" => finished = true,
                _ => {}
            },
            // The container is gone; start again.
            Err(PublishError::Validation(_)) => cp = Checkpoint::default(),
            Err(e) => return Err(e),
        }
    }

    let id = match cp.container_id.clone() {
        Some(id) => id,
        None => {
            check_limit(http, endpoints, token, input.ig_user_id).await?;
            let share = if input.share_to_feed { "true" } else { "false" };
            let body = graph_post(
                http,
                endpoints,
                &format!("{}/media", input.ig_user_id),
                &[
                    ("media_type", "REELS"),
                    ("upload_type", "resumable"),
                    ("caption", input.caption),
                    ("share_to_feed", share),
                ],
                token,
            )
            .await?;
            let id = body
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| PublishError::Transient("Instagram did not return a container id".into()))?
                .to_owned();
            cp.container_id = Some(id.clone());
            save(sink, Phase::Uploading, &cp)?;
            sink.progress(10);
            id
        }
    };

    if !finished && !cp.uploaded {
        rupload(
            http,
            endpoints,
            &format!("ig-api-upload/{GRAPH_VERSION}/{id}"),
            token,
            input.path,
        )
        .await?;
        cp.uploaded = true;
        save(sink, Phase::RemoteProcessing, &cp)?;
        sink.progress(70);
    }

    if !finished {
        let started = tokio::time::Instant::now();
        loop {
            let (code, status) = container_status(http, endpoints, token, &id).await?;
            match code.as_str() {
                "FINISHED" => break,
                "PUBLISHED" => {
                    return Ok(Published {
                        media_id: id,
                        url: profile_url(input.username),
                    })
                }
                "ERROR" => return Err(PublishError::RemoteProcessingFailed(status)),
                "EXPIRED" => {
                    save(sink, Phase::Uploading, &Checkpoint::default())?;
                    return Err(PublishError::Transient(
                        "Instagram let the upload expire. Retry to upload it again.".into(),
                    ));
                }
                _ if started.elapsed() >= poll.max_wait => {
                    return Err(PublishError::Transient(
                        "Instagram is still processing the video. Retry in a few minutes.".into(),
                    ))
                }
                _ => tokio::time::sleep(poll.interval).await,
            }
        }
    }
    sink.progress(90);

    let body = graph_post(
        http,
        endpoints,
        &format!("{}/media_publish", input.ig_user_id),
        &[("creation_id", id.as_str())],
        token,
    )
    .await?;
    let media_id = body
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| PublishError::Transient("Instagram did not return the post id".into()))?
        .to_owned();
    cp.media_id = Some(media_id.clone());
    save(sink, Phase::Publishing, &cp)?;
    let url = permalink(http, endpoints, token, &media_id, input.username).await;
    sink.progress(100);
    Ok(Published { media_id, url })
}

#[cfg(test)]
mod tests {
    use super::super::testing::{clip, media, Sink};
    use super::*;
    use crate::oauth::http::client as http_client;
    use serde_json::json;
    use std::time::Duration;
    use wiremock::matchers::{body_string_contains, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn poll() -> PollPolicy {
        PollPolicy {
            interval: Duration::from_millis(1),
            max_wait: Duration::from_secs(2),
        }
    }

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

    fn input(f: &Fx) -> Input<'_> {
        Input {
            ig_user_id: "IG1",
            username: "me.reels",
            path: &f.file,
            caption: "Hello #reels",
            share_to_feed: true,
        }
    }

    async fn run(f: &Fx, cp: Checkpoint, sink: &mut Sink) -> Result<Published, PublishError> {
        publish(
            &http_client(),
            &f.endpoints,
            &SecretString::new("page-1"),
            &input(f),
            cp,
            &poll(),
            sink,
        )
        .await
    }

    async fn mount_limit(f: &Fx, usage: u32) {
        Mock::given(method("GET"))
            .and(path("/graph/IG1/content_publishing_limit"))
            .and(header("authorization", "Bearer page-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [{"quota_usage": usage, "config": {"quota_total": 100, "quota_duration": 86400}}]
            })))
            .mount(&f.server)
            .await;
    }

    async fn mount_status(f: &Fx, status_code: &str, times: Option<u64>) {
        let m = Mock::given(method("GET"))
            .and(path("/graph/C1"))
            .and(query_param("fields", "status_code,status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status_code": status_code, "status": "Error: Unsupported codec", "id": "C1"
            })));
        match times {
            Some(n) => m.up_to_n_times(n).mount(&f.server).await,
            None => m.mount(&f.server).await,
        }
    }

    async fn mount_publish(f: &Fx, expect: u64) {
        Mock::given(method("POST"))
            .and(path("/graph/IG1/media_publish"))
            .and(body_string_contains("creation_id=C1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "M1"})))
            .expect(expect)
            .mount(&f.server)
            .await;
        Mock::given(method("GET"))
            .and(path("/graph/M1"))
            .and(query_param("fields", "permalink"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"permalink": "https://www.instagram.com/reel/abc/"})),
            )
            .mount(&f.server)
            .await;
    }

    async fn mount_upload(f: &Fx, expect: u64) {
        Mock::given(method("POST"))
            .and(path(format!(
                "/rupload/ig-api-upload/{}/C1",
                super::super::GRAPH_VERSION
            )))
            .and(header("authorization", "OAuth page-1"))
            .and(header("offset", "0"))
            .and(header("file_size", "256"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"success": true})))
            .expect(expect)
            .mount(&f.server)
            .await;
    }

    #[tokio::test]
    async fn publishes_a_reel_after_upload_and_processing() {
        let f = fx().await;
        mount_limit(&f, 3).await;
        Mock::given(method("POST"))
            .and(path("/graph/IG1/media"))
            .and(body_string_contains("media_type=REELS"))
            .and(body_string_contains("upload_type=resumable"))
            .and(body_string_contains("caption=Hello+%23reels"))
            .and(body_string_contains("share_to_feed=true"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "C1"})))
            .expect(1)
            .mount(&f.server)
            .await;
        mount_upload(&f, 1).await;
        mount_status(&f, "IN_PROGRESS", Some(1)).await;
        mount_status(&f, "FINISHED", None).await;
        mount_publish(&f, 1).await;
        let mut sink = Sink::default();
        let out = run(&f, Checkpoint::default(), &mut sink).await.unwrap();
        assert_eq!(out.media_id, "M1");
        assert_eq!(out.url, "https://www.instagram.com/reel/abc/");
        let first: Checkpoint = serde_json::from_value(sink.saved[0].1.clone()).unwrap();
        assert_eq!(first.container_id.as_deref(), Some("C1"));
        assert!(!first.uploaded, "the container is saved before any bytes are sent");
        let last: Checkpoint = serde_json::from_value(sink.saved.last().unwrap().1.clone()).unwrap();
        assert_eq!(last.media_id.as_deref(), Some("M1"));
        assert!(sink.pct.windows(2).all(|w| w[0] <= w[1]), "{:?}", sink.pct);
    }

    #[tokio::test]
    async fn an_uploaded_container_is_not_uploaded_again() {
        let f = fx().await;
        mount_upload(&f, 0).await;
        mount_status(&f, "FINISHED", None).await;
        mount_publish(&f, 1).await;
        let cp = Checkpoint {
            container_id: Some("C1".into()),
            uploaded: true,
            media_id: None,
        };
        let out = run(&f, cp, &mut Sink::default()).await.unwrap();
        assert_eq!(out.media_id, "M1");
    }

    #[tokio::test]
    async fn a_crash_after_publishing_is_not_posted_twice() {
        let f = fx().await;
        mount_status(&f, "PUBLISHED", None).await;
        mount_publish(&f, 0).await;
        let cp = Checkpoint {
            container_id: Some("C1".into()),
            uploaded: true,
            media_id: None,
        };
        let out = run(&f, cp, &mut Sink::default()).await.unwrap();
        assert_eq!(out.url, "https://www.instagram.com/me.reels/");
        let done = Checkpoint {
            container_id: Some("C1".into()),
            uploaded: true,
            media_id: Some("M1".into()),
        };
        let out = run(&f, done, &mut Sink::default()).await.unwrap();
        assert_eq!(out.url, "https://www.instagram.com/reel/abc/");
    }

    #[tokio::test]
    async fn processing_errors_are_reported_with_metas_reason() {
        let f = fx().await;
        mount_status(&f, "ERROR", None).await;
        mount_publish(&f, 0).await;
        let cp = Checkpoint {
            container_id: Some("C1".into()),
            uploaded: true,
            media_id: None,
        };
        match run(&f, cp, &mut Sink::default()).await {
            Err(PublishError::RemoteProcessingFailed(m)) => assert!(m.contains("Unsupported codec"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn a_used_up_daily_limit_stops_before_creating_a_container() {
        let f = fx().await;
        mount_limit(&f, 100).await;
        Mock::given(method("POST"))
            .and(path("/graph/IG1/media"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "C1"})))
            .expect(0)
            .mount(&f.server)
            .await;
        match run(&f, Checkpoint::default(), &mut Sink::default()).await {
            Err(PublishError::QuotaExhausted(m)) => assert!(m.contains("100"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn a_rejected_upload_keeps_the_container_for_retry() {
        let f = fx().await;
        mount_status(&f, "IN_PROGRESS", None).await;
        Mock::given(method("POST"))
            .and(path(format!(
                "/rupload/ig-api-upload/{}/C1",
                super::super::GRAPH_VERSION
            )))
            .respond_with(ResponseTemplate::new(500).set_body_json(json!({"debug_info": {"message": "x"}})))
            .mount(&f.server)
            .await;
        let cp = Checkpoint {
            container_id: Some("C1".into()),
            uploaded: false,
            media_id: None,
        };
        let mut sink = Sink::default();
        assert!(matches!(run(&f, cp, &mut sink).await, Err(PublishError::Transient(_))));
        assert!(sink
            .saved
            .iter()
            .all(|(_, cp)| cp["container_id"] == "C1" && cp["uploaded"] == false));
    }

    fn meta_with(text: &str) -> ResolvedMetadata {
        ResolvedMetadata {
            text: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn caption_and_video_limits() {
        let ok = media(1080, 1920, 0, 20_000);
        assert!(validate(&meta_with("Hello #reels @friend"), &ok).is_empty());
        assert!(!validate(&meta_with(&"x".repeat(MAX_CAPTION_CHARS + 1)), &ok).is_empty());
        let tags: String = (0..=MAX_HASHTAGS).map(|i| format!("#t{i} ")).collect();
        assert!(validate(&meta_with(&tags), &ok)[0].contains("hashtags"));
        let mentions: String = (0..=MAX_MENTIONS).map(|i| format!("@u{i} ")).collect();
        assert!(validate(&meta_with(&mentions), &ok)[0].contains("mentions"));
        assert!(!validate(&meta_with(""), &media(1080, 1920, 0, MIN_MS - 1)).is_empty());
        assert!(!validate(&meta_with(""), &media(1080, 1920, 0, MAX_MS + 1)).is_empty());
        let big = MediaInfo {
            size_bytes: MAX_BYTES + 1,
            ..ok.clone()
        };
        assert!(validate(&meta_with(""), &big)[0].contains("MB"));
        let audio_only = MediaInfo { video: None, ..ok };
        assert!(!validate(&meta_with(""), &audio_only).is_empty());
    }
}
