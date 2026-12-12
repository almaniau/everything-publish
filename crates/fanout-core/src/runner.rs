//! Runs one publish job end to end: claim, validate, fresh session, checkpointed publish,
//! and result bookkeeping. Dispatches on the job's platform (Bluesky, YouTube, TikTok). Assisted
//! Manual jobs (Instagram) are never claimed: the user posts them.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use reqwest::Client;
use uuid::Uuid;

use crate::accounts::{self, AccountStatus};
use crate::adapters::bluesky::api::{Api, Endpoints};
use crate::adapters::bluesky::auth::fresh_session;
use crate::adapters::bluesky::publish::{publish, Checkpoint, PollPolicy, PostInput, Progress};
use crate::adapters::{registry, tiktok, youtube, Phase, PublishError};
use crate::db::Db;
use crate::error::{CoreError, CoreResult};
use crate::jobs::{self, JobStatus, Privacy};
use crate::oauth::dpop::NonceStore;
use crate::platform::PlatformId;
use crate::secrets::SecretStore;
use crate::videos;

pub struct RunnerCtx {
    pub db: Arc<Mutex<Db>>,
    pub secrets: Arc<dyn SecretStore>,
    pub http: Client,
    pub nonces: Arc<NonceStore>,
    pub endpoints: Endpoints,
    pub poll: PollPolicy,
    pub youtube: youtube::Endpoints,
    pub tiktok: tiktok::Endpoints,
}

fn with_db<T>(ctx: &RunnerCtx, f: impl FnOnce(&Db) -> CoreResult<T>) -> CoreResult<T> {
    let guard = ctx
        .db
        .lock()
        .map_err(|_| CoreError::Invalid("the local database is unavailable".into()))?;
    f(&guard)
}

fn checkpoint_of(ctx: &RunnerCtx, job_id: Uuid) -> Checkpoint {
    with_db(ctx, |db| jobs::get(db, job_id))
        .ok()
        .and_then(|j| serde_json::from_str(&j.checkpoint_json).ok())
        .unwrap_or_default()
}

/// Run a pending job to completion. Returns the final status. A job someone else already
/// claimed is left alone and its current status returned, and so is an Assisted Manual job,
/// which waits for the user to post it and mark it posted.
pub async fn run_job(ctx: &RunnerCtx, job_id: Uuid) -> CoreResult<JobStatus> {
    let current = with_db(ctx, |db| jobs::get(db, job_id))?;
    if current.platform.parse().is_ok_and(registry::is_manual) {
        return Ok(current.status);
    }
    if !with_db(ctx, |db| jobs::claim(db, job_id))? {
        return Ok(with_db(ctx, |db| jobs::get(db, job_id))?.status);
    }
    let (job, video) = with_db(ctx, |db| {
        let job = jobs::get(db, job_id)?;
        let video = videos::get(db, job.video_id)?;
        Ok((job, video))
    })?;
    let outcome = attempt(ctx, &job, &video).await;
    with_db(ctx, |db| match outcome {
        Ok(Outcome::Published { id, url }) => {
            jobs::mark_published(db, job_id, &id, &url)?;
            Ok(JobStatus::Published)
        }
        Ok(Outcome::Limited { id, url, code, message }) => {
            jobs::mark_limited(db, job_id, &id, &url, code, &message)?;
            Ok(JobStatus::Limited)
        }
        Err(e) => {
            if e == PublishError::NeedsReauth {
                accounts::set_status(db, job.account_id, AccountStatus::NeedsReauth)?;
            }
            tracing::info!(job = %job_id, code = e.code(), "publish job did not complete");
            jobs::mark_error(db, job_id, &e)
        }
    })
}

/// How a job ended when the platform accepted the post.
enum Outcome {
    Published {
        id: String,
        url: String,
    },
    /// Posted, with a restriction the platform imposed (shown to the user).
    Limited {
        id: String,
        url: String,
        code: &'static str,
        message: String,
    },
}

async fn attempt(ctx: &RunnerCtx, job: &jobs::Job, video: &videos::Video) -> Result<Outcome, PublishError> {
    let platform = job
        .platform
        .parse::<PlatformId>()
        .map_err(|_| PublishError::Validation(format!("Unknown platform {}.", job.platform)))?;
    let issues = registry::validate(platform, &job.metadata, &video.media_info());
    if !issues.is_empty() {
        return Err(PublishError::Validation(issues.join(" ")));
    }
    match platform {
        PlatformId::Bluesky => attempt_bluesky(ctx, job, video).await,
        PlatformId::Youtube => attempt_youtube(ctx, job, video).await,
        PlatformId::Tiktok => attempt_tiktok(ctx, job, video).await,
        other => Err(PublishError::Validation(format!(
            "Publishing to {} is not available yet.",
            other.as_str()
        ))),
    }
}

async fn attempt_bluesky(ctx: &RunnerCtx, job: &jobs::Job, video: &videos::Video) -> Result<Outcome, PublishError> {
    let input = PostInput {
        text: job.metadata.text.clone(),
        alt: job.metadata.alt.clone(),
        path: PathBuf::from(&video.source_path),
        aspect: video.width.zip(video.height),
    };
    let api = Api {
        http: &ctx.http,
        nonces: &ctx.nonces,
        endpoints: &ctx.endpoints,
    };
    let mut sink = DbProgress {
        db: ctx.db.clone(),
        job_id: job.id,
    };
    let secrets = ctx.secrets.as_ref();

    let session = fresh_session(&ctx.http, &ctx.nonces, &ctx.db, secrets, job.account_id, false).await?;
    let first = publish(&api, &session, &input, checkpoint_of(ctx, job.id), &ctx.poll, &mut sink).await;
    let published = match first {
        // The access token can expire during a long upload: refresh once and resume.
        Err(PublishError::NeedsReauth) => {
            let session = fresh_session(&ctx.http, &ctx.nonces, &ctx.db, secrets, job.account_id, true).await?;
            publish(&api, &session, &input, checkpoint_of(ctx, job.id), &ctx.poll, &mut sink).await?
        }
        other => other?,
    };
    Ok(Outcome::Published {
        id: published.uri,
        url: published.url,
    })
}

/// The job's saved checkpoint, or a fresh one if none (or an unreadable one) is stored.
fn saved_checkpoint<T: serde::de::DeserializeOwned + Default>(ctx: &RunnerCtx, job_id: Uuid) -> T {
    with_db(ctx, |db| jobs::get(db, job_id))
        .ok()
        .and_then(|j| serde_json::from_str(&j.checkpoint_json).ok())
        .unwrap_or_default()
}

async fn attempt_youtube(ctx: &RunnerCtx, job: &jobs::Job, video: &videos::Video) -> Result<Outcome, PublishError> {
    let body = youtube::metadata::upload_body(&job.metadata);
    let path = PathBuf::from(&video.source_path);
    let input = youtube::upload::UploadInput {
        path: &path,
        body: &body,
        chunk_bytes: youtube::upload::CHUNK_BYTES,
    };
    let mut sink = DbProgress {
        db: ctx.db.clone(),
        job_id: job.id,
    };
    let secrets = ctx.secrets.as_ref();
    let fresh = |force| youtube::auth::fresh_access(&ctx.http, &ctx.youtube, &ctx.db, secrets, job.account_id, force);
    let checkpoint = || -> youtube::upload::Checkpoint { saved_checkpoint(ctx, job.id) };

    let access = fresh(false).await?;
    let first = youtube::upload::publish(&ctx.http, &ctx.youtube, &access, &input, checkpoint(), &mut sink).await;
    let up = match first {
        Err(PublishError::NeedsReauth) => {
            let access = fresh(true).await?;
            youtube::upload::publish(&ctx.http, &ctx.youtube, &access, &input, checkpoint(), &mut sink).await?
        }
        other => other?,
    };
    let url = youtube::video_url(&up.video_id, youtube::metadata::is_short(&video.media_info()));
    let requested = job.metadata.privacy.unwrap_or(Privacy::Private);
    if up.privacy == "private" && requested != Privacy::Private {
        return Ok(Outcome::Limited {
            id: up.video_id,
            url,
            code: "private_only",
            message: "YouTube kept this video private. Google can lock uploads to private until your Google Cloud project passes the free YouTube API audit; see the YouTube setup guide.".into(),
        });
    }
    Ok(Outcome::Published { id: up.video_id, url })
}

async fn attempt_tiktok(ctx: &RunnerCtx, job: &jobs::Job, video: &videos::Video) -> Result<Outcome, PublishError> {
    let path = PathBuf::from(&video.source_path);
    let input = tiktok::upload::UploadInput {
        path: &path,
        chunk_bytes: tiktok::upload::CHUNK_BYTES,
        min_chunk_bytes: tiktok::upload::MIN_CHUNK_BYTES,
    };
    let mut sink = DbProgress {
        db: ctx.db.clone(),
        job_id: job.id,
    };
    let secrets = ctx.secrets.as_ref();
    let fresh = |force| tiktok::auth::fresh_access(&ctx.http, &ctx.tiktok, &ctx.db, secrets, job.account_id, force);
    let checkpoint = || -> tiktok::upload::Checkpoint { saved_checkpoint(ctx, job.id) };

    let access = fresh(false).await?;
    let first = tiktok::upload::publish(
        &ctx.http,
        &ctx.tiktok,
        &access,
        &input,
        checkpoint(),
        &ctx.poll,
        &mut sink,
    )
    .await;
    let sent = match first {
        Err(PublishError::NeedsReauth) => {
            let access = fresh(true).await?;
            tiktok::upload::publish(
                &ctx.http,
                &ctx.tiktok,
                &access,
                &input,
                checkpoint(),
                &ctx.poll,
                &mut sink,
            )
            .await?
        }
        other => other?,
    };
    Ok(Outcome::Limited {
        id: sent.publish_id,
        url: "https://www.tiktok.com/".into(),
        code: "draft_inbox",
        message: "Sent to your TikTok inbox as a draft. Open TikTok on your phone to finish posting.".into(),
    })
}

/// Persists checkpoints and progress to SQLite.
struct DbProgress {
    db: Arc<Mutex<Db>>,
    job_id: Uuid,
}

impl DbProgress {
    fn save(&mut self, phase: Phase, cp: &impl serde::Serialize) -> Result<(), PublishError> {
        let fail = |e: String| PublishError::Transient(format!("could not save progress: {e}"));
        let json = serde_json::to_string(cp).map_err(|e| fail(e.to_string()))?;
        let db = self.db.lock().map_err(|_| fail("database unavailable".into()))?;
        jobs::save_checkpoint(&db, self.job_id, phase, &json).map_err(|e| fail(e.to_string()))
    }

    fn set_pct(&mut self, pct: u8) {
        if let Ok(db) = self.db.lock() {
            let _ = jobs::set_progress(&db, self.job_id, pct);
        }
    }
}

impl youtube::upload::Progress for DbProgress {
    fn checkpoint(&mut self, phase: Phase, cp: &youtube::upload::Checkpoint) -> Result<(), PublishError> {
        self.save(phase, cp)
    }

    fn progress(&mut self, pct: u8) {
        self.set_pct(pct);
    }
}

impl tiktok::upload::Progress for DbProgress {
    fn checkpoint(&mut self, phase: Phase, cp: &tiktok::upload::Checkpoint) -> Result<(), PublishError> {
        self.save(phase, cp)
    }

    fn progress(&mut self, pct: u8) {
        self.set_pct(pct);
    }
}

impl Progress for DbProgress {
    fn checkpoint(&mut self, phase: Phase, cp: &Checkpoint) -> Result<(), PublishError> {
        self.save(phase, cp)
    }

    fn progress(&mut self, pct: u8) {
        self.set_pct(pct);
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
            video: Some(VideoStream {
                codec: "h264".into(),
                width: 1080,
                height: 1920,
                rotation: 0,
                fps: Some(30.0),
            }),
            audio: None,
        };
        let video = videos::insert(&db, &file, &media).unwrap().id;
        let job = jobs::create_now(
            &mut db,
            video,
            &[(
                account,
                ResolvedMetadata {
                    text: "Hello #fanout".into(),
                    alt: None,
                    ..Default::default()
                },
            )],
        )
        .unwrap()
        .remove(0)
        .id;
        let ctx = RunnerCtx {
            db: Arc::new(Mutex::new(db)),
            secrets,
            http: client(),
            nonces: Arc::new(NonceStore::default()),
            endpoints: Endpoints {
                video_service: Url::parse(&w.base()).unwrap(),
                allow_insecure: true,
            },
            poll: PollPolicy {
                interval: Duration::from_millis(5),
                max_wait: Duration::from_secs(2),
            },
            youtube: youtube::Endpoints::default(),
            tiktok: tiktok::Endpoints::default(),
        };
        Setup {
            w,
            ctx,
            job,
            account,
            _dir: dir,
        }
    }

    async fn mount_publish_path(w: &World) {
        Mock::given(path("/xrpc/com.atproto.server.getServiceAuth"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token":"svc"})))
            .mount(&w.server)
            .await;
        Mock::given(path("/xrpc/app.bsky.video.uploadVideo"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"jobStatus":{"jobId":"j1","state":"JOB_STATE_CREATED"}})),
            )
            .mount(&w.server)
            .await;
        Mock::given(path("/xrpc/app.bsky.video.getJobStatus"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"jobStatus":{"jobId":"j1","state":"JOB_STATE_COMPLETED","blob":blob()}})),
            )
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
    async fn job_future_is_send_so_the_app_can_spawn_it() {
        fn assert_send<T: Send>(_: &T) {}
        let s = setup(5_000, 3600).await;
        let fut = run_job(&s.ctx, s.job);
        assert_send(&fut);
        drop(fut);
    }

    #[tokio::test]
    async fn publishes_and_records_link() {
        let s = setup(5_000, 3600).await;
        mount_publish_path(&s.w).await;
        Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"uri":"at://did/app.bsky.feed.post/k","cid":"c"})),
            )
            .expect(1)
            .mount(&s.w.server)
            .await;
        assert_eq!(run_job(&s.ctx, s.job).await.unwrap(), JobStatus::Published);
        let j = job(&s);
        assert_eq!(j.status, JobStatus::Published);
        assert_eq!(j.remote_id.as_deref(), Some("at://did/app.bsky.feed.post/k"));
        assert!(j
            .remote_url
            .unwrap()
            .starts_with(&format!("https://bsky.app/profile/{DID}/post/")));
        let cp: Checkpoint = serde_json::from_str(&j.checkpoint_json).unwrap();
        assert!(cp.rkey.is_some() && cp.blob.is_some() && cp.uri.is_some());
        assert_eq!(
            run_job(&s.ctx, s.job).await.unwrap(),
            JobStatus::Published,
            "rerun is a no-op"
        );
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
        let uploads =
            s.w.server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .filter(|r| r.url.path().ends_with("uploadVideo"))
                .count();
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

    mod youtube_jobs {
        use super::*;
        use crate::adapters::youtube::auth::{save as yt_save, Channel, Connected};
        use crate::credentials::{self, NewClientCredential};
        use crate::jobs::Privacy;
        use crate::oauth::oauth2::TokenSet;
        use crate::platform::PlatformId;
        use crate::secrets::SecretString;
        use time::OffsetDateTime;
        use wiremock::matchers::method;
        use wiremock::MockServer;

        struct Yt {
            server: MockServer,
            ctx: RunnerCtx,
            job: Uuid,
            _dir: tempfile::TempDir,
        }

        fn meta(privacy: Privacy, title: Option<&str>) -> ResolvedMetadata {
            ResolvedMetadata {
                text: "Description #shorts".into(),
                alt: None,
                title: title.map(str::to_owned),
                privacy: Some(privacy),
                made_for_kids: Some(false),
            }
        }

        async fn yt(meta: ResolvedMetadata) -> Yt {
            let server = MockServer::start().await;
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("clip.mp4");
            std::fs::write(&file, vec![1u8; 256]).unwrap();
            let mut db = Db::open_in_memory().unwrap();
            let secrets = Arc::new(MemorySecretStore::new());
            let credential = credentials::create(
                &mut db,
                secrets.as_ref(),
                NewClientCredential {
                    platform: PlatformId::Youtube,
                    client_id: "cid".into(),
                    client_secret: Some(SecretString::new("cs")),
                    redirect_mode: None,
                    redirect_port: None,
                    instance_url: None,
                },
            )
            .unwrap()
            .id;
            let connected = Connected {
                credential_id: credential,
                channel: Channel {
                    id: "UC1".into(),
                    title: "Chan".into(),
                    handle: Some("@chan".into()),
                },
                tokens: TokenSet {
                    access: SecretString::new("ya29.a"),
                    refresh: Some(SecretString::new("1//r")),
                    expires_at: Some(OffsetDateTime::now_utc() + time::Duration::hours(1)),
                    scope: String::new(),
                },
            };
            let account = yt_save(&mut db, secrets.as_ref(), &connected).unwrap().id;
            let media = MediaInfo {
                size_bytes: 256,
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
            };
            let video = videos::insert(&db, &file, &media).unwrap().id;
            let job = jobs::create_now(&mut db, video, &[(account, meta)])
                .unwrap()
                .remove(0)
                .id;
            let ctx = RunnerCtx {
                db: Arc::new(Mutex::new(db)),
                secrets,
                http: client(),
                nonces: Arc::new(NonceStore::default()),
                endpoints: Endpoints::default(),
                poll: PollPolicy::default(),
                youtube: youtube::Endpoints::local(&server.uri()),
                tiktok: tiktok::Endpoints::default(),
            };
            Yt {
                server,
                ctx,
                job,
                _dir: dir,
            }
        }

        async fn mount_upload(y: &Yt, privacy: &str) {
            Mock::given(method("POST"))
                .and(path("/upload/youtube/v3/videos"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .insert_header("location", format!("{}/upload/s1", y.server.uri()).as_str()),
                )
                .mount(&y.server)
                .await;
            Mock::given(method("PUT"))
                .and(path("/upload/s1"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(json!({"id": "vidA", "status": {"privacyStatus": privacy}})),
                )
                .mount(&y.server)
                .await;
        }

        fn job(y: &Yt) -> jobs::Job {
            jobs::get(&y.ctx.db.lock().unwrap(), y.job).unwrap()
        }

        #[tokio::test]
        async fn publishes_a_short_and_links_the_shorts_player() {
            let y = yt(meta(Privacy::Public, Some("My short"))).await;
            mount_upload(&y, "public").await;
            assert_eq!(run_job(&y.ctx, y.job).await.unwrap(), JobStatus::Published);
            let j = job(&y);
            assert_eq!(j.remote_id.as_deref(), Some("vidA"));
            assert_eq!(j.remote_url.as_deref(), Some("https://www.youtube.com/shorts/vidA"));
            let start = y.server.received_requests().await.unwrap().remove(0);
            let body: serde_json::Value = serde_json::from_slice(&start.body).unwrap();
            assert_eq!(body["snippet"]["title"], "My short");
            assert_eq!(body["status"]["privacyStatus"], "public");
        }

        #[tokio::test]
        async fn a_video_youtube_kept_private_is_limited_not_published() {
            let y = yt(meta(Privacy::Public, Some("t"))).await;
            mount_upload(&y, "private").await;
            assert_eq!(run_job(&y.ctx, y.job).await.unwrap(), JobStatus::Limited);
            let j = job(&y);
            assert_eq!(j.error_code.as_deref(), Some("private_only"));
            assert!(j.error_message.unwrap().contains("private"));
            assert!(j.remote_url.is_some());
        }

        #[tokio::test]
        async fn a_private_upload_that_was_asked_for_is_published() {
            let y = yt(meta(Privacy::Private, Some("t"))).await;
            mount_upload(&y, "private").await;
            assert_eq!(run_job(&y.ctx, y.job).await.unwrap(), JobStatus::Published);
        }

        #[tokio::test]
        async fn missing_title_fails_before_any_network_call() {
            let y = yt(meta(Privacy::Public, None)).await;
            assert_eq!(run_job(&y.ctx, y.job).await.unwrap(), JobStatus::Failed);
            assert_eq!(job(&y).error_code.as_deref(), Some("validation"));
            assert!(y.server.received_requests().await.unwrap().is_empty());
        }

        #[tokio::test]
        async fn quota_exhaustion_fails_with_a_reset_hint() {
            let y = yt(meta(Privacy::Public, Some("t"))).await;
            Mock::given(method("POST"))
                .respond_with(
                    ResponseTemplate::new(403)
                        .set_body_json(json!({"error": {"message": "quota", "errors": [{"reason": "quotaExceeded"}]}})),
                )
                .mount(&y.server)
                .await;
            assert_eq!(run_job(&y.ctx, y.job).await.unwrap(), JobStatus::Failed);
            let j = job(&y);
            assert_eq!(j.error_code.as_deref(), Some("quota_exhausted"));
            assert!(j.error_message.unwrap().contains("midnight Pacific"));
        }

        #[tokio::test]
        async fn a_rejected_token_is_refreshed_once_then_the_upload_resumes() {
            let y = yt(meta(Privacy::Public, Some("t"))).await;
            Mock::given(method("POST"))
                .and(path("/upload/youtube/v3/videos"))
                .respond_with(ResponseTemplate::new(401))
                .up_to_n_times(1)
                .mount(&y.server)
                .await;
            Mock::given(path("/token"))
                .and(body_string_contains("grant_type=refresh_token"))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(json!({"access_token": "ya29.b", "expires_in": 3600})),
                )
                .expect(1)
                .mount(&y.server)
                .await;
            mount_upload(&y, "public").await;
            assert_eq!(run_job(&y.ctx, y.job).await.unwrap(), JobStatus::Published);
        }
    }

    mod tiktok_jobs {
        use super::*;
        use crate::adapters::tiktok::auth::{save as tt_save, Connected, User};
        use crate::credentials::{self, NewClientCredential};
        use crate::oauth::oauth2::TokenSet;
        use crate::platform::PlatformId;
        use crate::secrets::SecretString;
        use time::OffsetDateTime;
        use wiremock::matchers::method;
        use wiremock::MockServer;

        struct Tt {
            server: MockServer,
            ctx: RunnerCtx,
            job: Uuid,
            _dir: tempfile::TempDir,
        }

        async fn tt() -> Tt {
            let server = MockServer::start().await;
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("clip.mp4");
            std::fs::write(&file, vec![1u8; 256]).unwrap();
            let mut db = Db::open_in_memory().unwrap();
            let secrets = Arc::new(MemorySecretStore::new());
            let credential = credentials::create(
                &mut db,
                secrets.as_ref(),
                NewClientCredential {
                    platform: PlatformId::Tiktok,
                    client_id: "ck".into(),
                    client_secret: Some(SecretString::new("cs")),
                    redirect_mode: None,
                    redirect_port: None,
                    instance_url: None,
                },
            )
            .unwrap()
            .id;
            let connected = Connected {
                credential_id: credential,
                user: User {
                    open_id: "o-1".into(),
                    display_name: "Ann".into(),
                },
                tokens: TokenSet {
                    access: SecretString::new("act.a"),
                    refresh: Some(SecretString::new("rft.a")),
                    expires_at: Some(OffsetDateTime::now_utc() + time::Duration::hours(1)),
                    scope: "user.info.basic,video.upload".into(),
                },
            };
            let account = tt_save(&mut db, secrets.as_ref(), &connected).unwrap().id;
            let media = MediaInfo {
                size_bytes: 256,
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
            };
            let video = videos::insert(&db, &file, &media).unwrap().id;
            let meta = ResolvedMetadata {
                text: "New clip #fyp".into(),
                ..Default::default()
            };
            let job = jobs::create_now(&mut db, video, &[(account, meta)])
                .unwrap()
                .remove(0)
                .id;
            let ctx = RunnerCtx {
                db: Arc::new(Mutex::new(db)),
                secrets,
                http: client(),
                nonces: Arc::new(NonceStore::default()),
                endpoints: Endpoints::default(),
                poll: PollPolicy::default(),
                youtube: youtube::Endpoints::default(),
                tiktok: crate::adapters::tiktok::Endpoints::local(&server.uri()),
            };
            Tt {
                server,
                ctx,
                job,
                _dir: dir,
            }
        }

        fn ok(data: serde_json::Value) -> serde_json::Value {
            json!({"data": data, "error": {"code": "ok", "message": "", "log_id": "l"}})
        }

        async fn mount_draft(t: &Tt) {
            Mock::given(method("POST"))
                .and(path("/v2/post/publish/inbox/video/init/"))
                .respond_with(ResponseTemplate::new(200).set_body_json(ok(json!({
                    "publish_id": "v_inbox_file~1",
                    "upload_url": format!("{}/upload/?upload_id=u1", t.server.uri())
                }))))
                .mount(&t.server)
                .await;
            Mock::given(method("PUT"))
                .and(path("/upload/"))
                .respond_with(ResponseTemplate::new(201))
                .mount(&t.server)
                .await;
            Mock::given(method("POST"))
                .and(path("/v2/post/publish/status/fetch/"))
                .respond_with(ResponseTemplate::new(200).set_body_json(ok(json!({"status": "SEND_TO_USER_INBOX"}))))
                .mount(&t.server)
                .await;
        }

        fn job(t: &Tt) -> jobs::Job {
            jobs::get(&t.ctx.db.lock().unwrap(), t.job).unwrap()
        }

        #[tokio::test]
        async fn a_tiktok_video_lands_in_the_inbox_as_a_draft() {
            let t = tt().await;
            mount_draft(&t).await;
            assert_eq!(run_job(&t.ctx, t.job).await.unwrap(), JobStatus::Limited);
            let j = job(&t);
            assert_eq!(j.error_code.as_deref(), Some("draft_inbox"));
            assert!(j.error_message.unwrap().contains("TikTok"));
            assert_eq!(j.remote_id.as_deref(), Some("v_inbox_file~1"));
            assert_eq!(j.remote_url.as_deref(), Some("https://www.tiktok.com/"));
        }

        #[tokio::test]
        async fn too_many_waiting_drafts_fails_with_a_hint() {
            let t = tt().await;
            Mock::given(method("POST"))
                .and(path("/v2/post/publish/inbox/video/init/"))
                .respond_with(ResponseTemplate::new(403).set_body_json(json!({
                    "error": {"code": "spam_risk_too_many_pending_share", "message": "m", "log_id": "l"}
                })))
                .mount(&t.server)
                .await;
            assert_eq!(run_job(&t.ctx, t.job).await.unwrap(), JobStatus::Failed);
            let j = job(&t);
            assert_eq!(j.error_code.as_deref(), Some("quota_exhausted"));
            assert!(j.error_message.unwrap().contains("TikTok app"));
        }

        #[tokio::test]
        async fn a_rejected_token_is_refreshed_once_then_the_draft_is_sent() {
            let t = tt().await;
            Mock::given(method("POST"))
                .and(path("/v2/post/publish/inbox/video/init/"))
                .respond_with(ResponseTemplate::new(401).set_body_json(json!({
                    "error": {"code": "access_token_invalid", "message": "m", "log_id": "l"}
                })))
                .up_to_n_times(1)
                .mount(&t.server)
                .await;
            Mock::given(path("/v2/oauth/token/"))
                .and(body_string_contains("grant_type=refresh_token"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "access_token": "act.b", "refresh_token": "rft.b", "expires_in": 86400
                })))
                .expect(1)
                .mount(&t.server)
                .await;
            mount_draft(&t).await;
            assert_eq!(run_job(&t.ctx, t.job).await.unwrap(), JobStatus::Limited);
        }
    }

    mod manual_jobs {
        use super::*;
        use crate::accounts;
        use crate::platform::PlatformId;

        #[tokio::test]
        async fn an_instagram_job_waits_for_the_user_and_sends_nothing() {
            let mut db = Db::open_in_memory().unwrap();
            let media = MediaInfo {
                size_bytes: 256,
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
            };
            let video = videos::insert(&db, std::path::Path::new("/v/clip.mp4"), &media)
                .unwrap()
                .id;
            let ig = accounts::add_manual(&mut db, PlatformId::Instagram, "me.reels")
                .unwrap()
                .id;
            let meta = ResolvedMetadata {
                text: "New reel".into(),
                ..Default::default()
            };
            let job = jobs::create_now(&mut db, video, &[(ig, meta)]).unwrap().remove(0).id;
            let ctx = RunnerCtx {
                db: Arc::new(Mutex::new(db)),
                secrets: Arc::new(MemorySecretStore::new()),
                http: client(),
                nonces: Arc::new(NonceStore::default()),
                // Any request would fail: nothing listens here.
                endpoints: Endpoints {
                    video_service: Url::parse("http://127.0.0.1:9").unwrap(),
                    allow_insecure: true,
                },
                poll: PollPolicy::default(),
                youtube: youtube::Endpoints::default(),
                tiktok: tiktok::Endpoints::default(),
            };
            assert_eq!(run_job(&ctx, job).await.unwrap(), JobStatus::Pending);
            let j = jobs::get(&ctx.db.lock().unwrap(), job).unwrap();
            assert_eq!((j.status, j.attempt), (JobStatus::Pending, 0));
        }
    }
}
