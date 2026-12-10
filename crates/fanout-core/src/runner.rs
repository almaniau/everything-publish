//! Runs one publish job end to end: claim, validate, fresh session, checkpointed publish,
//! and result bookkeeping. Phase 2 supports Bluesky only.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use reqwest::Client;
use uuid::Uuid;

use crate::accounts::{self, AccountStatus};
use crate::adapters::bluesky::api::{Api, Endpoints};
use crate::adapters::bluesky::auth::fresh_session;
use crate::adapters::bluesky::post;
use crate::adapters::bluesky::publish::{publish, Checkpoint, PollPolicy, PostInput, Progress};
use crate::adapters::{Phase, PublishError};
use crate::db::Db;
use crate::error::{CoreError, CoreResult};
use crate::jobs::{self, JobStatus};
use crate::oauth::dpop::NonceStore;
use crate::secrets::SecretStore;
use crate::videos;

pub struct RunnerCtx {
    pub db: Arc<Mutex<Db>>,
    pub secrets: Arc<dyn SecretStore>,
    pub http: Client,
    pub nonces: Arc<NonceStore>,
    pub endpoints: Endpoints,
    pub poll: PollPolicy,
}

/// Run a pending job to completion. Returns the final status. A job someone else already
/// claimed is left alone and its current status returned.
pub async fn run_job(_ctx: &RunnerCtx, _job_id: Uuid) -> CoreResult<JobStatus> {
    let _ = (
        PathBuf::new(),
        AccountStatus::Active,
        accounts::get,
        Api::<'static>::get_post,
        fresh_session,
        post::validate,
        publish,
        Checkpoint::default(),
        PostInput::clone,
        Phase::Uploading,
        PublishError::NeedsReauth,
        CoreError::Invalid(String::new()),
        jobs::claim,
        videos::get,
    );
    todo!()
}

/// Persists checkpoints and progress to SQLite.
struct DbProgress {
    db: Arc<Mutex<Db>>,
    job_id: Uuid,
}

impl Progress for DbProgress {
    fn checkpoint(&mut self, _phase: Phase, _cp: &Checkpoint) -> Result<(), PublishError> {
        let _ = (&self.db, self.job_id);
        todo!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::bluesky::api::test_util::blob;
    use crate::adapters::bluesky::auth::{save, test_support::connected};
    use crate::jobs::ResolvedMetadata;
    use crate::media::probe::{MediaInfo, VideoStream};
    use crate::oauth::atproto::test_world::{world, World, DID};
    use crate::oauth::http::client;
    use crate::secrets::MemorySecretStore;
    use serde_json::json;
    use std::time::Duration;
    use url::Url;
    use wiremock::matchers::{body_string_contains, path};
    use wiremock::{Mock, ResponseTemplate};

    struct Setup {
        w: World,
        ctx: RunnerCtx,
        job: Uuid,
        account: Uuid,
        _dir: tempfile::TempDir,
    }

    async fn setup(duration_ms: u64, token_ttl: i64) -> Setup {
        let w = world().await;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("clip.mp4");
        std::fs::write(&file, vec![0u8; 256]).unwrap();
        let mut db = Db::open_in_memory().unwrap();
        let secrets = Arc::new(MemorySecretStore::new());
        let account = save(&mut db, secrets.as_ref(), &connected(&w, token_ttl)).unwrap().id;
        let media = MediaInfo {
            size_bytes: 256,
            duration_ms: Some(duration_ms),
            container: "mp4".into(),
            video: Some(VideoStream { codec: "h264".into(), width: 1080, height: 1920, rotation: 0, fps: Some(30.0) }),
            audio: None,
        };
        let video = videos::insert(&db, &file, &media).unwrap().id;
        let job = jobs::create_now(&mut db, video, &[(account, ResolvedMetadata { text: "Hello #fanout".into(), alt: None })])
            .unwrap()
            .remove(0)
            .id;
        let ctx = RunnerCtx {
            db: Arc::new(Mutex::new(db)),
            secrets,
            http: client(),
            nonces: Arc::new(NonceStore::default()),
            endpoints: Endpoints { video_service: Url::parse(&w.base()).unwrap(), allow_insecure: true },
            poll: PollPolicy { interval: Duration::from_millis(5), max_wait: Duration::from_secs(2) },
        };
        Setup { w, ctx, job, account, _dir: dir }
    }

    async fn mount_publish_path(w: &World) {
        Mock::given(path("/xrpc/com.atproto.server.getServiceAuth"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token":"svc"})))
            .mount(&w.server)
            .await;
        Mock::given(path("/xrpc/app.bsky.video.uploadVideo"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"jobStatus":{"jobId":"j1","state":"JOB_STATE_CREATED"}})))
            .mount(&w.server)
            .await;
        Mock::given(path("/xrpc/app.bsky.video.getJobStatus"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"jobStatus":{"jobId":"j1","state":"JOB_STATE_COMPLETED","blob":blob()}})))
            .mount(&w.server)
            .await;
        Mock::given(path("/xrpc/com.atproto.repo.getRecord"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error":"RecordNotFound"})))
            .mount(&w.server)
            .await;
    }

    fn job(s: &Setup) -> jobs::Job {
        jobs::get(&s.ctx.db.lock().unwrap(), s.job).unwrap()
    }

    #[tokio::test]
    async fn publishes_and_records_link() {
        let s = setup(5_000, 3600).await;
        mount_publish_path(&s.w).await;
        Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"uri":"at://did/app.bsky.feed.post/k","cid":"c"})))
            .expect(1)
            .mount(&s.w.server)
            .await;
        assert_eq!(run_job(&s.ctx, s.job).await.unwrap(), JobStatus::Published);
        let j = job(&s);
        assert_eq!(j.status, JobStatus::Published);
        assert_eq!(j.remote_id.as_deref(), Some("at://did/app.bsky.feed.post/k"));
        assert!(j.remote_url.unwrap().starts_with(&format!("https://bsky.app/profile/{DID}/post/")));
        let cp: Checkpoint = serde_json::from_str(&j.checkpoint_json).unwrap();
        assert!(cp.rkey.is_some() && cp.blob.is_some() && cp.uri.is_some());
        assert_eq!(run_job(&s.ctx, s.job).await.unwrap(), JobStatus::Published, "rerun is a no-op");
    }

    #[tokio::test]
    async fn invalid_media_fails_without_network() {
        let s = setup(11 * 60 * 1000, 3600).await;
        assert_eq!(run_job(&s.ctx, s.job).await.unwrap(), JobStatus::Failed);
        let j = job(&s);
        assert_eq!(j.error_code.as_deref(), Some("validation"));
        assert!(j.error_message.unwrap().contains("10 minutes"));
        assert!(s.w.server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn expired_token_mid_publish_is_refreshed_once() {
        let s = setup(5_000, 3600).await;
        mount_publish_path(&s.w).await;
        Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
            .respond_with(ResponseTemplate::new(401).set_body_json(json!({"error":"ExpiredToken"})))
            .up_to_n_times(1)
            .mount(&s.w.server)
            .await;
        Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"uri":"at://u","cid":"c"})))
            .mount(&s.w.server)
            .await;
        let mut refreshed = s.w.token_response(DID);
        refreshed["access_token"] = json!("at-2");
        Mock::given(path("/oauth/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(refreshed))
            .expect(1)
            .mount(&s.w.server)
            .await;
        assert_eq!(run_job(&s.ctx, s.job).await.unwrap(), JobStatus::Published);
        let uploads = s.w.server.received_requests().await.unwrap().iter().filter(|r| r.url.path().ends_with("uploadVideo")).count();
        assert_eq!(uploads, 1, "resumed from checkpoint, no second upload");
    }

    #[tokio::test]
    async fn revoked_session_parks_job_and_account() {
        let s = setup(5_000, 60).await;
        Mock::given(path("/oauth/token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error":"invalid_grant"})))
            .mount(&s.w.server)
            .await;
        assert_eq!(run_job(&s.ctx, s.job).await.unwrap(), JobStatus::NeedsReauth);
        let status = accounts::get(&s.ctx.db.lock().unwrap(), s.account).unwrap().status;
        assert_eq!(status, AccountStatus::NeedsReauth);
    }

    #[tokio::test]
    async fn remote_failure_is_recorded() {
        let s = setup(5_000, 3600).await;
        Mock::given(path("/xrpc/com.atproto.server.getServiceAuth"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "30"))
            .mount(&s.w.server)
            .await;
        assert_eq!(run_job(&s.ctx, s.job).await.unwrap(), JobStatus::Failed);
        assert_eq!(job(&s).error_code.as_deref(), Some("rate_limited"));
    }
}
