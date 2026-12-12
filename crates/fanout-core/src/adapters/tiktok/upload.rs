//! Upload a video to the user's TikTok inbox as a draft (Content Posting API, `FILE_UPLOAD`).
//!
//! The `publish_id` is saved before any bytes are sent. After a crash, a job whose upload
//! finished only asks TikTok for the draft's status, so it never sends a second draft; an
//! upload cut off midway is abandoned (TikTok never delivers it) and started again.

use std::io::SeekFrom;
use std::path::Path;
use std::time::Instant;

use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use url::Url;

use super::Endpoints;
use crate::adapters::bluesky::publish::PollPolicy;
use crate::adapters::{Phase, PublishError};
use crate::oauth::http::{check_endpoint, read_json};
use crate::secrets::SecretString;

const MB: u64 = 1024 * 1024;
/// TikTok's smallest chunk; files under it go up in one piece.
pub const MIN_CHUNK_BYTES: u64 = 5 * MB;
/// TikTok's largest chunk (the last chunk may be bigger, up to 128 MB).
pub const MAX_CHUNK_BYTES: u64 = 64 * MB;
/// Fanout's preferred chunk size.
pub const CHUNK_BYTES: u64 = 10 * MB;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkPlan {
    pub chunk_size: u64,
    pub total_chunks: u64,
}

impl ChunkPlan {
    /// Inclusive byte ranges; the last chunk takes the remainder.
    pub fn ranges(&self, total: u64) -> Vec<(u64, u64)> {
        (0..self.total_chunks)
            .map(|i| {
                let start = i * self.chunk_size;
                let end = if i + 1 == self.total_chunks {
                    total - 1
                } else {
                    start + self.chunk_size - 1
                };
                (start, end)
            })
            .collect()
    }
}

/// Chunks for a file of `total` bytes: `total_chunks` is `total / chunk_size` rounded down,
/// as TikTok requires, so the last chunk is between one and two chunk sizes (at most 128 MB).
pub fn chunk_plan(total: u64, preferred: u64) -> Result<ChunkPlan, PublishError> {
    chunk_plan_with(total, preferred, MIN_CHUNK_BYTES)
}

fn chunk_plan_with(total: u64, preferred: u64, min: u64) -> Result<ChunkPlan, PublishError> {
    if total == 0 {
        return Err(PublishError::Validation("The video file is empty.".into()));
    }
    if total > super::metadata::MAX_BYTES {
        return Err(PublishError::Validation(
            "TikTok accepts video files up to 4 GB.".into(),
        ));
    }
    let chunk = preferred.clamp(min, MAX_CHUNK_BYTES.max(min));
    if total <= chunk {
        return Ok(ChunkPlan {
            chunk_size: total,
            total_chunks: 1,
        });
    }
    Ok(ChunkPlan {
        chunk_size: chunk,
        total_chunks: total / chunk,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checkpoint {
    pub publish_id: Option<String>,
    pub upload_url: Option<String>,
    /// Every chunk was accepted; from here on only the status is checked.
    pub uploaded: bool,
}

pub trait Progress: Send {
    fn checkpoint(&mut self, phase: Phase, cp: &Checkpoint) -> Result<(), PublishError>;
    fn progress(&mut self, pct: u8);
}

pub struct UploadInput<'a> {
    pub path: &'a Path,
    pub chunk_bytes: u64,
    /// [`MIN_CHUNK_BYTES`] in the app; smaller in tests.
    pub min_chunk_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub publish_id: String,
}

fn net() -> PublishError {
    PublishError::Transient("could not reach TikTok".into())
}

/// The pre-signed upload URL must be https on a TikTok API host with no explicit port (or the
/// local test server), so a tampered response cannot send the file elsewhere.
pub fn check_upload_url(endpoints: &Endpoints, raw: &str) -> Result<Url, PublishError> {
    let bad = || PublishError::Transient("TikTok returned an unexpected upload address".into());
    let url = check_endpoint(raw, endpoints.allow_insecure).map_err(|_| bad())?;
    let host = url.host_str().unwrap_or_default();
    let ok = if endpoints.allow_insecure {
        Some(host) == endpoints.api.host_str() && url.port_or_known_default() == endpoints.api.port_or_known_default()
    } else {
        url.scheme() == "https" && url.port().is_none() && host.ends_with(".tiktokapis.com")
    };
    if ok {
        Ok(url)
    } else {
        Err(bad())
    }
}

/// MIME type TikTok expects for the file, from its extension.
pub fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        _ => "video/mp4",
    }
}

async fn api_post(
    http: &Client,
    endpoints: &Endpoints,
    access: &SecretString,
    path: &str,
    body: &Value,
) -> Result<Value, PublishError> {
    let url = endpoints
        .api(path)
        .map_err(|_| PublishError::Transient("bad TikTok API address".into()))?;
    let bytes = serde_json::to_vec(body).map_err(|e| PublishError::Transient(e.to_string()))?;
    let resp = http
        .post(url)
        .bearer_auth(access.expose())
        .header("content-type", "application/json; charset=UTF-8")
        .body(bytes)
        .send()
        .await
        .map_err(|_| net())?;
    let status = resp.status();
    let json = read_json(resp).await.unwrap_or(Value::Null);
    let code = json.pointer("/error/code").and_then(Value::as_str).unwrap_or("ok");
    if !status.is_success() || code != "ok" {
        return Err(map_error(status, &json));
    }
    Ok(json)
}

async fn init(
    http: &Client,
    endpoints: &Endpoints,
    access: &SecretString,
    total: u64,
    plan: ChunkPlan,
) -> Result<(String, Url), PublishError> {
    let body = json!({
        "source_info": {
            "source": "FILE_UPLOAD",
            "video_size": total,
            "chunk_size": plan.chunk_size,
            "total_chunk_count": plan.total_chunks,
        }
    });
    let resp = api_post(http, endpoints, access, "post/publish/inbox/video/init/", &body).await?;
    let text = |p: &str| resp.pointer(p).and_then(Value::as_str).filter(|s| !s.is_empty());
    let id =
        text("/data/publish_id").ok_or_else(|| PublishError::Transient("TikTok did not return a publish id".into()))?;
    let url = text("/data/upload_url")
        .ok_or_else(|| PublishError::Transient("TikTok did not return an upload address".into()))?;
    Ok((id.to_owned(), check_upload_url(endpoints, url)?))
}

async fn status(
    http: &Client,
    endpoints: &Endpoints,
    access: &SecretString,
    publish_id: &str,
) -> Result<(String, String), PublishError> {
    let body = json!({ "publish_id": publish_id });
    let resp = api_post(http, endpoints, access, "post/publish/status/fetch/", &body).await?;
    let text = |p: &str| resp.pointer(p).and_then(Value::as_str).unwrap_or_default().to_owned();
    Ok((text("/data/status"), text("/data/fail_reason")))
}

fn delivered(status: &str) -> bool {
    matches!(status, "SEND_TO_USER_INBOX" | "PUBLISH_COMPLETE")
}

async fn wait_for_inbox(
    http: &Client,
    endpoints: &Endpoints,
    access: &SecretString,
    publish_id: &str,
    poll: &PollPolicy,
) -> Result<(), PublishError> {
    let deadline = Instant::now() + poll.max_wait;
    loop {
        let (s, reason) = status(http, endpoints, access, publish_id).await?;
        if delivered(&s) {
            return Ok(());
        }
        if s == "FAILED" {
            return Err(PublishError::RemoteProcessingFailed(format!(
                "TikTok could not process the video ({reason})."
            )));
        }
        if Instant::now() >= deadline {
            return Err(PublishError::Transient(
                "TikTok is still processing the video; Fanout will check again".into(),
            ));
        }
        tokio::time::sleep(poll.interval).await;
    }
}

fn pct(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 100;
    }
    u8::try_from(done.saturating_mul(100) / total).unwrap_or(100)
}

async fn send_chunks(
    http: &Client,
    upload: &Url,
    input: &UploadInput<'_>,
    total: u64,
    plan: ChunkPlan,
    sink: &mut dyn Progress,
) -> Result<(), PublishError> {
    let read_err = |e: std::io::Error| PublishError::Transient(format!("could not read the video file: {e}"));
    let mut file = tokio::fs::File::open(input.path)
        .await
        .map_err(|e| PublishError::Validation(format!("Could not read the video file ({e}).")))?;
    sink.progress(0);
    for (start, end) in plan.ranges(total) {
        file.seek(SeekFrom::Start(start)).await.map_err(read_err)?;
        let len =
            usize::try_from(end - start + 1).map_err(|_| PublishError::Validation("Video chunk too large.".into()))?;
        let mut buf = vec![0u8; len];
        file.read_exact(&mut buf).await.map_err(read_err)?;
        let resp = http
            .put(upload.clone())
            .header("content-type", content_type(input.path))
            .header("content-range", format!("bytes {start}-{end}/{total}"))
            .body(buf)
            .send()
            .await
            .map_err(|_| net())?;
        let status = resp.status();
        if !status.is_success() {
            return Err(map_error(status, &read_json(resp).await.unwrap_or(Value::Null)));
        }
        sink.progress(pct(end + 1, total));
    }
    Ok(())
}

/// Send the file to the inbox (or finish a send a crash interrupted) and wait until TikTok
/// has delivered the draft.
pub async fn publish(
    http: &Client,
    endpoints: &Endpoints,
    access: &SecretString,
    input: &UploadInput<'_>,
    checkpoint: Checkpoint,
    poll: &PollPolicy,
    sink: &mut dyn Progress,
) -> Result<Sent, PublishError> {
    if let Some(id) = checkpoint.publish_id.clone() {
        if checkpoint.uploaded {
            wait_for_inbox(http, endpoints, access, &id, poll).await?;
            return Ok(Sent { publish_id: id });
        }
        let (s, _) = status(http, endpoints, access, &id).await?;
        if delivered(&s) {
            return Ok(Sent { publish_id: id });
        }
        if s == "PROCESSING_DOWNLOAD" {
            wait_for_inbox(http, endpoints, access, &id, poll).await?;
            return Ok(Sent { publish_id: id });
        }
        // Cut off midway (or failed): TikTok never delivers it, so start a fresh draft.
    }
    let total = tokio::fs::metadata(input.path)
        .await
        .map_err(|e| PublishError::Validation(format!("Could not read the video file ({e}).")))?
        .len();
    let plan = chunk_plan_with(total, input.chunk_bytes, input.min_chunk_bytes)?;
    let (id, upload) = init(http, endpoints, access, total, plan).await?;
    let mut cp = Checkpoint {
        publish_id: Some(id.clone()),
        upload_url: Some(upload.to_string()),
        uploaded: false,
    };
    sink.checkpoint(Phase::Uploading, &cp)?;
    send_chunks(http, &upload, input, total, plan, sink).await?;
    cp.uploaded = true;
    sink.checkpoint(Phase::RemoteProcessing, &cp)?;
    wait_for_inbox(http, endpoints, access, &id, poll).await?;
    Ok(Sent { publish_id: id })
}

const MAX_MESSAGE_CHARS: usize = 200;

/// Map a TikTok error response to a retry decision.
pub fn map_error(status: StatusCode, body: &Value) -> PublishError {
    let code = body.pointer("/error/code").and_then(Value::as_str).unwrap_or_default();
    let message: String = body
        .pointer("/error/message")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .unwrap_or("no details")
        .chars()
        .take(MAX_MESSAGE_CHARS)
        .collect();
    match code {
        "spam_risk_too_many_pending_share" => {
            return PublishError::QuotaExhausted(
                "TikTok allows only a few drafts waiting in your inbox. Post or delete the waiting drafts in the TikTok app, then retry."
                    .into(),
            )
        }
        "spam_risk_too_many_posts" | "spam_risk_user_banned_from_posting" | "spam_risk" => {
            return PublishError::QuotaExhausted(
                "TikTok is limiting how often this account can post right now. Try again tomorrow.".into(),
            )
        }
        "access_token_invalid" | "scope_not_authorized" | "scope_permission_missed" => {
            return PublishError::NeedsReauth
        }
        "rate_limit_exceeded" => return PublishError::RateLimited { retry_after_secs: None },
        _ => {}
    }
    match status.as_u16() {
        401 => PublishError::NeedsReauth,
        429 => PublishError::RateLimited { retry_after_secs: None },
        400 | 403 | 404 | 413 => PublishError::Validation(format!("TikTok rejected the upload: {message}")),
        _ => PublishError::Transient(format!("TikTok returned {status}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::bluesky::publish::PollPolicy;
    use crate::adapters::{Phase, PublishError};
    use crate::secrets::SecretString;
    use reqwest::StatusCode;
    use serde_json::{json, Value};
    use std::time::Duration;
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const MB: u64 = 1024 * 1024;

    #[test]
    fn chunk_plans_follow_tiktoks_rules() {
        let plan = |total, pref| chunk_plan(total, pref).unwrap();
        assert_eq!(
            plan(4 * MB, 10 * MB),
            ChunkPlan {
                chunk_size: 4 * MB,
                total_chunks: 1
            }
        );
        assert_eq!(
            plan(5 * MB, 10 * MB),
            ChunkPlan {
                chunk_size: 5 * MB,
                total_chunks: 1
            }
        );
        assert_eq!(
            plan(64 * MB, 10 * MB),
            ChunkPlan {
                chunk_size: 10 * MB,
                total_chunks: 6
            }
        );
        assert_eq!(
            plan(200 * MB, 10 * MB),
            ChunkPlan {
                chunk_size: 10 * MB,
                total_chunks: 20
            }
        );
        // Preferred sizes are clamped to 5..=64 MB.
        assert_eq!(
            plan(100 * MB, MB),
            ChunkPlan {
                chunk_size: 5 * MB,
                total_chunks: 20
            }
        );
        assert_eq!(
            plan(300 * MB, 100 * MB),
            ChunkPlan {
                chunk_size: 64 * MB,
                total_chunks: 4
            }
        );
        // The last chunk takes the remainder and stays under 128 MB.
        let p = plan(4 * 1024 * MB, 64 * MB);
        assert_eq!(p.total_chunks, 64);
        assert!(4 * 1024 * MB - (p.total_chunks - 1) * p.chunk_size <= 128 * MB);
        assert!(chunk_plan(0, 10 * MB).is_err());
        assert!(chunk_plan(4 * 1024 * MB + 1, 10 * MB).is_err());
    }

    #[test]
    fn chunk_ranges_cover_the_file_exactly() {
        let p = ChunkPlan {
            chunk_size: 10,
            total_chunks: 3,
        };
        assert_eq!(p.ranges(35), vec![(0, 9), (10, 19), (20, 34)]);
        let one = ChunkPlan {
            chunk_size: 7,
            total_chunks: 1,
        };
        assert_eq!(one.ranges(7), vec![(0, 6)]);
    }

    #[derive(Default)]
    struct Sink {
        saved: Vec<(Phase, Checkpoint)>,
        pct: Vec<u8>,
    }

    impl Progress for Sink {
        fn checkpoint(&mut self, phase: Phase, cp: &Checkpoint) -> Result<(), PublishError> {
            self.saved.push((phase, cp.clone()));
            Ok(())
        }
        fn progress(&mut self, pct: u8) {
            self.pct.push(pct);
        }
    }

    struct Fx {
        server: MockServer,
        endpoints: Endpoints,
        _dir: tempfile::TempDir,
        file: std::path::PathBuf,
    }

    const SIZE: usize = 2_500;

    async fn fx() -> Fx {
        let server = MockServer::start().await;
        let endpoints = Endpoints::local(&server.uri());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("clip.mp4");
        std::fs::write(&file, vec![7u8; SIZE]).unwrap();
        Fx {
            server,
            endpoints,
            _dir: dir,
            file,
        }
    }

    fn poll() -> PollPolicy {
        PollPolicy {
            interval: Duration::from_millis(5),
            max_wait: Duration::from_secs(5),
        }
    }

    fn input(f: &Fx) -> UploadInput<'_> {
        UploadInput {
            path: &f.file,
            chunk_bytes: 1_000,
            min_chunk_bytes: 1_000,
        }
    }

    fn ok(data: Value) -> Value {
        json!({"data": data, "error": {"code": "ok", "message": "", "log_id": "l"}})
    }

    async fn mount_init(f: &Fx) {
        Mock::given(method("POST"))
            .and(path("/v2/post/publish/inbox/video/init/"))
            .and(header("authorization", "Bearer act.1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok(json!({
                "publish_id": "v_inbox_file~1",
                "upload_url": format!("{}/upload/?upload_id=u1", f.server.uri())
            }))))
            .expect(1)
            .mount(&f.server)
            .await;
    }

    async fn mount_chunks(f: &Fx) {
        Mock::given(method("PUT"))
            .and(path("/upload/"))
            .respond_with(ResponseTemplate::new(206))
            .mount(&f.server)
            .await;
    }

    async fn mount_status(f: &Fx, statuses: &[&str]) {
        for (i, s) in statuses.iter().enumerate() {
            let m = Mock::given(method("POST"))
                .and(path("/v2/post/publish/status/fetch/"))
                .and(body_partial_json(json!({"publish_id": "v_inbox_file~1"})))
                .respond_with(ResponseTemplate::new(200).set_body_json(ok(json!({"status": s, "fail_reason": "x"}))));
            if i + 1 < statuses.len() {
                m.up_to_n_times(1).mount(&f.server).await;
            } else {
                m.mount(&f.server).await;
            }
        }
    }

    fn access() -> SecretString {
        SecretString::new("act.1")
    }

    #[tokio::test]
    async fn a_video_goes_to_the_inbox_in_chunks_and_is_tracked_until_delivered() {
        let f = fx().await;
        mount_init(&f).await;
        mount_chunks(&f).await;
        mount_status(&f, &["PROCESSING_UPLOAD", "SEND_TO_USER_INBOX"]).await;
        let mut sink = Sink::default();
        let sent = publish(
            &reqwest::Client::new(),
            &f.endpoints,
            &access(),
            &input(&f),
            Checkpoint::default(),
            &poll(),
            &mut sink,
        )
        .await
        .unwrap();
        assert_eq!(sent.publish_id, "v_inbox_file~1");

        let reqs = f.server.received_requests().await.unwrap();
        let init: Value = serde_json::from_slice(&reqs[0].body).unwrap();
        assert_eq!(init["source_info"]["source"], "FILE_UPLOAD");
        assert_eq!(init["source_info"]["video_size"], SIZE);
        assert_eq!(init["source_info"]["chunk_size"], 1_000);
        assert_eq!(init["source_info"]["total_chunk_count"], 2);
        let puts: Vec<_> = reqs.iter().filter(|r| r.method.as_str() == "PUT").collect();
        let range = |i: usize| {
            puts[i]
                .headers
                .get("content-range")
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(puts.len(), 2);
        assert_eq!(range(0), "bytes 0-999/2500");
        assert_eq!(range(1), "bytes 1000-2499/2500");
        assert_eq!(puts[1].body.len(), 1_500);
        assert_eq!(puts[0].headers.get("content-type").unwrap(), "video/mp4");
        assert!(
            puts[0].headers.get("authorization").is_none(),
            "upload URL is pre-signed"
        );

        // The publish id is saved before any bytes are sent, then marked uploaded.
        assert_eq!(sink.saved[0].0, Phase::Uploading);
        assert_eq!(sink.saved[0].1.publish_id.as_deref(), Some("v_inbox_file~1"));
        assert!(!sink.saved[0].1.uploaded);
        let last = sink.saved.last().unwrap();
        assert_eq!(last.0, Phase::RemoteProcessing);
        assert!(last.1.uploaded);
        assert_eq!(sink.pct.last(), Some(&100));
    }

    #[tokio::test]
    async fn after_a_crash_past_the_upload_only_the_status_is_checked() {
        let f = fx().await;
        mount_status(&f, &["SEND_TO_USER_INBOX"]).await;
        let cp = Checkpoint {
            publish_id: Some("v_inbox_file~1".into()),
            upload_url: None,
            uploaded: true,
        };
        let sent = publish(
            &reqwest::Client::new(),
            &f.endpoints,
            &access(),
            &input(&f),
            cp,
            &poll(),
            &mut Sink::default(),
        )
        .await
        .unwrap();
        assert_eq!(sent.publish_id, "v_inbox_file~1");
        let reqs = f.server.received_requests().await.unwrap();
        assert!(
            reqs.iter().all(|r| r.url.path() == "/v2/post/publish/status/fetch/"),
            "no second draft"
        );
    }

    #[tokio::test]
    async fn an_upload_cut_off_before_the_end_starts_over() {
        let f = fx().await;
        Mock::given(method("POST"))
            .and(path("/v2/post/publish/status/fetch/"))
            .and(body_partial_json(json!({"publish_id": "v_inbox_file~old"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok(json!({"status": "PROCESSING_UPLOAD"}))))
            .expect(1)
            .mount(&f.server)
            .await;
        mount_init(&f).await;
        mount_chunks(&f).await;
        mount_status(&f, &["SEND_TO_USER_INBOX"]).await;
        let cp = Checkpoint {
            publish_id: Some("v_inbox_file~old".into()),
            upload_url: Some(format!("{}/upload/?upload_id=old", f.server.uri())),
            uploaded: false,
        };
        let sent = publish(
            &reqwest::Client::new(),
            &f.endpoints,
            &access(),
            &input(&f),
            cp,
            &poll(),
            &mut Sink::default(),
        )
        .await
        .unwrap();
        assert_eq!(sent.publish_id, "v_inbox_file~1");
    }

    #[tokio::test]
    async fn a_draft_tiktok_could_not_process_fails_with_its_reason() {
        let f = fx().await;
        Mock::given(method("POST"))
            .and(path("/v2/post/publish/status/fetch/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok(json!({
                "status": "FAILED", "fail_reason": "file_format_check_failed"
            }))))
            .mount(&f.server)
            .await;
        let cp = Checkpoint {
            publish_id: Some("v_inbox_file~1".into()),
            upload_url: None,
            uploaded: true,
        };
        let e = publish(
            &reqwest::Client::new(),
            &f.endpoints,
            &access(),
            &input(&f),
            cp,
            &poll(),
            &mut Sink::default(),
        )
        .await
        .unwrap_err();
        match e {
            PublishError::RemoteProcessingFailed(m) => assert!(m.contains("file_format_check_failed"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn an_upload_address_on_another_host_is_refused() {
        let f = fx().await;
        Mock::given(method("POST"))
            .and(path("/v2/post/publish/inbox/video/init/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok(json!({
                "publish_id": "v_inbox_file~1", "upload_url": "https://evil.example/upload/"
            }))))
            .mount(&f.server)
            .await;
        let e = publish(
            &reqwest::Client::new(),
            &f.endpoints,
            &access(),
            &input(&f),
            Checkpoint::default(),
            &poll(),
            &mut Sink::default(),
        )
        .await
        .unwrap_err();
        assert!(matches!(e, PublishError::Transient(_)), "{e:?}");
        assert!(f
            .server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .all(|r| r.method.as_str() != "PUT"));
    }

    #[test]
    fn upload_hosts_must_be_tiktoks_own_over_https() {
        let prod = Endpoints::default();
        assert!(check_upload_url(&prod, "https://open-upload.tiktokapis.com/upload/?upload_id=1").is_ok());
        assert!(check_upload_url(&prod, "https://open-upload-i18n.tiktokapis.com/upload/").is_ok());
        assert!(check_upload_url(&prod, "http://open-upload.tiktokapis.com/upload/").is_err());
        assert!(check_upload_url(&prod, "https://tiktokapis.com.evil.example/upload/").is_err());
        assert!(check_upload_url(&prod, "https://open-upload.tiktokapis.com:8443/upload/").is_err());
    }

    #[test]
    fn errors_map_to_clear_retry_decisions() {
        let body = |code: &str| json!({"error": {"code": code, "message": "m", "log_id": "l"}});
        let pending = map_error(StatusCode::FORBIDDEN, &body("spam_risk_too_many_pending_share"));
        match pending {
            PublishError::QuotaExhausted(m) => assert!(m.contains("TikTok app"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            map_error(StatusCode::UNAUTHORIZED, &body("access_token_invalid")),
            PublishError::NeedsReauth
        );
        assert_eq!(
            map_error(StatusCode::FORBIDDEN, &body("scope_not_authorized")),
            PublishError::NeedsReauth
        );
        assert!(matches!(
            map_error(StatusCode::TOO_MANY_REQUESTS, &body("rate_limit_exceeded")),
            PublishError::RateLimited { .. }
        ));
        assert!(matches!(
            map_error(StatusCode::BAD_REQUEST, &body("invalid_params")),
            PublishError::Validation(_)
        ));
        assert!(matches!(
            map_error(StatusCode::BAD_GATEWAY, &Value::Null),
            PublishError::Transient(_)
        ));
    }

    #[test]
    fn content_types_follow_the_file_extension() {
        assert_eq!(content_type(std::path::Path::new("/a/b.MP4")), "video/mp4");
        assert_eq!(content_type(std::path::Path::new("/a/b.mov")), "video/quicktime");
        assert_eq!(content_type(std::path::Path::new("/a/b.webm")), "video/webm");
        assert_eq!(content_type(std::path::Path::new("/a/b")), "video/mp4");
    }
}
