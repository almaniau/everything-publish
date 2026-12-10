//! Checkpointed Bluesky publish: record key first, then upload, remote processing, and an
//! idempotent `createRecord`. Every durable remote step is checkpointed before the next one,
//! so a crash or quit resumes without double-posting.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::api::{pds_service_did, Api, Session, VideoJobState};
use super::post::{build_record, new_tid, post_url};
use crate::adapters::{Phase, PublishError};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checkpoint {
    pub rkey: Option<String>,
    pub upload_job_id: Option<String>,
    pub blob: Option<Value>,
    pub uri: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PostInput {
    pub text: String,
    pub alt: Option<String>,
    pub path: PathBuf,
    pub aspect: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub uri: String,
    pub url: String,
    pub rkey: String,
}

#[derive(Debug, Clone, Copy)]
pub struct PollPolicy {
    pub interval: Duration,
    pub max_wait: Duration,
}

impl Default for PollPolicy {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(2),
            max_wait: Duration::from_secs(15 * 60),
        }
    }
}

/// Persists progress. Returning an error aborts the publish (the checkpoint could not be saved,
/// so continuing would risk a duplicate post after a crash).
pub trait Progress: Send {
    fn checkpoint(&mut self, phase: Phase, cp: &Checkpoint) -> Result<(), PublishError>;
    fn progress(&mut self, _pct: u8) {}
}

pub async fn publish(
    api: &Api<'_>,
    session: &Session,
    input: &PostInput,
    mut cp: Checkpoint,
    poll: &PollPolicy,
    progress: &mut dyn Progress,
) -> Result<Published, PublishError> {
    let done = |uri: String, rkey: &str| Published {
        url: post_url(&session.did, rkey),
        uri,
        rkey: rkey.to_owned(),
    };
    if let (Some(uri), Some(rkey)) = (&cp.uri, &cp.rkey) {
        return Ok(done(uri.clone(), rkey));
    }

    let (rkey, resumed) = match cp.rkey.clone() {
        Some(k) => (k, true),
        None => {
            let k = new_tid();
            cp.rkey = Some(k.clone());
            progress.checkpoint(Phase::Uploading, &cp)?;
            (k, false)
        }
    };

    // A resumed job may have posted before the crash: never post twice.
    if resumed {
        if let Some(r) = api.get_post(session, &rkey).await? {
            cp.uri = Some(r.uri.clone());
            progress.checkpoint(Phase::Publishing, &cp)?;
            return Ok(done(r.uri, &rkey));
        }
    }

    let blob = match cp.blob.clone() {
        Some(b) => b,
        None => {
            let job_id = match cp.upload_job_id.clone() {
                Some(j) => j,
                None => {
                    let token = api
                        .service_auth(session, &pds_service_did(&session.pds), "com.atproto.repo.uploadBlob")
                        .await?;
                    let ext = input
                        .path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("mp4")
                        .to_ascii_lowercase();
                    let job = api
                        .upload_video(&token, &session.did, &input.path, &format!("{rkey}.{ext}"))
                        .await?;
                    cp.upload_job_id = Some(job.job_id.clone());
                    progress.checkpoint(Phase::RemoteProcessing, &cp)?;
                    job.job_id
                }
            };
            let blob = wait_for_blob(api, &job_id, poll, progress).await?;
            cp.blob = Some(blob.clone());
            progress.checkpoint(Phase::Publishing, &cp)?;
            blob
        }
    };

    let record = build_record(
        &input.text,
        input.alt.as_deref(),
        &blob,
        input.aspect,
        &crate::ids::now_rfc3339(),
    );
    let uri = match api.create_post(session, &rkey, &record).await {
        Ok(r) => r.uri,
        Err(PublishError::NeedsReauth) => return Err(PublishError::NeedsReauth),
        // The response may have been lost after the record was written.
        Err(e) => match api.get_post(session, &rkey).await {
            Ok(Some(r)) => r.uri,
            _ => return Err(e),
        },
    };
    cp.uri = Some(uri.clone());
    progress.checkpoint(Phase::Publishing, &cp)?;
    Ok(done(uri, &rkey))
}

async fn wait_for_blob(
    api: &Api<'_>,
    job_id: &str,
    poll: &PollPolicy,
    progress: &mut dyn Progress,
) -> Result<Value, PublishError> {
    let started = tokio::time::Instant::now();
    loop {
        match api.job_status(job_id).await?.state {
            VideoJobState::Completed { blob } => return Ok(blob),
            VideoJobState::Failed(reason) => return Err(PublishError::RemoteProcessingFailed(reason)),
            VideoJobState::Processing { progress: pct } => {
                if let Some(p) = pct {
                    progress.progress(p);
                }
            }
        }
        if started.elapsed() >= poll.max_wait {
            return Err(PublishError::Transient(
                "Bluesky is taking longer than expected to process the video.".into(),
            ));
        }
        tokio::time::sleep(poll.interval).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::bluesky::api::test_util::{blob, endpoints, session, DID};
    use crate::oauth::dpop::NonceStore;
    use crate::oauth::http::client;
    use serde_json::json;
    use wiremock::matchers::{body_partial_json, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[derive(Default)]
    struct Recorder {
        saved: Vec<(Phase, Checkpoint)>,
        fail_on: Option<usize>,
    }

    impl Progress for Recorder {
        fn checkpoint(&mut self, phase: Phase, cp: &Checkpoint) -> Result<(), PublishError> {
            if self.fail_on == Some(self.saved.len()) {
                return Err(PublishError::Transient("disk full".into()));
            }
            self.saved.push((phase, cp.clone()));
            Ok(())
        }
    }

    fn fast() -> PollPolicy {
        PollPolicy {
            interval: Duration::from_millis(5),
            max_wait: Duration::from_millis(500),
        }
    }

    fn input(dir: &tempfile::TempDir) -> PostInput {
        let p = dir.path().join("clip.mp4");
        std::fs::write(&p, vec![1u8; 512]).unwrap();
        PostInput {
            text: "Hello #rust".into(),
            alt: Some("demo".into()),
            path: p,
            aspect: Some((1080, 1920)),
        }
    }

    async fn mount_upload_path(server: &MockServer) {
        Mock::given(path("/xrpc/com.atproto.server.getServiceAuth"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token":"svc"})))
            .mount(server)
            .await;
        Mock::given(path("/xrpc/app.bsky.video.uploadVideo"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"jobStatus":{"jobId":"job-1","state":"JOB_STATE_CREATED"}})),
            )
            .mount(server)
            .await;
        Mock::given(path("/xrpc/app.bsky.video.getJobStatus"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"jobStatus":{"jobId":"job-1","state":"JOB_STATE_ENCODING","progress":50}})),
            )
            .up_to_n_times(1)
            .mount(server)
            .await;
        Mock::given(path("/xrpc/app.bsky.video.getJobStatus"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"jobStatus":{"jobId":"job-1","state":"JOB_STATE_COMPLETED","blob":blob()}})),
            )
            .mount(server)
            .await;
    }

    async fn mount_record_missing(server: &MockServer) {
        Mock::given(path("/xrpc/com.atproto.repo.getRecord"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error":"RecordNotFound"})))
            .mount(server)
            .await;
    }

    async fn run(
        server: &MockServer,
        input: &PostInput,
        cp: Checkpoint,
        rec: &mut Recorder,
    ) -> Result<Published, PublishError> {
        let (http, nonces, ep) = (client(), NonceStore::default(), endpoints(server));
        let api = Api {
            http: &http,
            nonces: &nonces,
            endpoints: &ep,
        };
        publish(&api, &session(server), input, cp, &fast(), rec).await
    }

    #[tokio::test]
    async fn happy_path_checkpoints_each_durable_step() {
        let server = MockServer::start().await;
        mount_upload_path(&server).await;
        mount_record_missing(&server).await;
        Mock::given(method("POST"))
            .and(path("/xrpc/com.atproto.repo.createRecord"))
            .and(body_partial_json(json!({"record":{"text":"Hello #rust","embed":{"$type":"app.bsky.embed.video","video":blob(),"alt":"demo","aspectRatio":{"width":1080,"height":1920}}}})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"uri":"at://did/app.bsky.feed.post/k","cid":"c"})))
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let mut rec = Recorder::default();
        let out = run(&server, &input(&dir), Checkpoint::default(), &mut rec)
            .await
            .unwrap();

        let phases: Vec<Phase> = rec.saved.iter().map(|(p, _)| *p).collect();
        assert_eq!(
            phases,
            vec![
                Phase::Uploading,
                Phase::RemoteProcessing,
                Phase::Publishing,
                Phase::Publishing
            ]
        );
        let rkey = rec.saved[0].1.rkey.clone().unwrap();
        assert_eq!(rkey.len(), 13);
        assert_eq!(rec.saved[1].1.upload_job_id.as_deref(), Some("job-1"));
        assert_eq!(rec.saved[2].1.blob, Some(blob()));
        assert_eq!(rec.saved[3].1.uri.as_deref(), Some("at://did/app.bsky.feed.post/k"));
        assert_eq!(out.rkey, rkey);
        assert_eq!(out.url, format!("https://bsky.app/profile/{DID}/post/{rkey}"));
        let create = server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.url.path().ends_with("createRecord"))
            .unwrap();
        let body: Value = serde_json::from_slice(&create.body).unwrap();
        assert_eq!(body["rkey"], rkey.as_str(), "the pre-generated key is used");
    }

    #[tokio::test]
    async fn resume_with_blob_skips_upload() {
        let server = MockServer::start().await;
        mount_record_missing(&server).await;
        Mock::given(path("/xrpc/app.bsky.video.uploadVideo"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&server)
            .await;
        Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"uri":"at://u","cid":"c"})))
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let cp = Checkpoint {
            rkey: Some("3kresume00000".into()),
            upload_job_id: Some("job-1".into()),
            blob: Some(blob()),
            uri: None,
        };
        let out = run(&server, &input(&dir), cp, &mut Recorder::default()).await.unwrap();
        assert_eq!(out.rkey, "3kresume00000");
    }

    #[tokio::test]
    async fn resume_with_job_id_polls_without_reuploading() {
        let server = MockServer::start().await;
        mount_upload_path(&server).await;
        mount_record_missing(&server).await;
        Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"uri":"at://u","cid":"c"})))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let cp = Checkpoint {
            rkey: Some("3kresume00000".into()),
            upload_job_id: Some("job-1".into()),
            ..Default::default()
        };
        run(&server, &input(&dir), cp, &mut Recorder::default()).await.unwrap();
        let reqs = server.received_requests().await.unwrap();
        assert!(!reqs.iter().any(|r| r.url.path().ends_with("uploadVideo")));
    }

    #[tokio::test]
    async fn existing_record_is_reconciled_not_reposted() {
        let server = MockServer::start().await;
        Mock::given(path("/xrpc/com.atproto.repo.getRecord"))
            .and(query_param("rkey", "3kdone0000000"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"uri":"at://already","cid":"c","value":{}})))
            .mount(&server)
            .await;
        Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let cp = Checkpoint {
            rkey: Some("3kdone0000000".into()),
            blob: Some(blob()),
            ..Default::default()
        };
        let mut rec = Recorder::default();
        let out = run(&server, &input(&dir), cp, &mut rec).await.unwrap();
        assert_eq!(out.uri, "at://already");
        assert_eq!(rec.saved.last().unwrap().1.uri.as_deref(), Some("at://already"));
    }

    #[tokio::test]
    async fn already_published_checkpoint_returns_immediately() {
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let cp = Checkpoint {
            rkey: Some("3kdone0000000".into()),
            uri: Some("at://x".into()),
            ..Default::default()
        };
        let out = run(&server, &input(&dir), cp, &mut Recorder::default()).await.unwrap();
        assert_eq!(out.uri, "at://x");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn create_failure_with_record_present_counts_as_published() {
        let server = MockServer::start().await;
        Mock::given(path("/xrpc/com.atproto.repo.getRecord"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error":"RecordNotFound"})))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(path("/xrpc/com.atproto.repo.getRecord"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"uri":"at://landed","cid":"c","value":{}})))
            .mount(&server)
            .await;
        Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
            .respond_with(ResponseTemplate::new(504))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let cp = Checkpoint {
            rkey: Some("3kx0000000000".into()),
            blob: Some(blob()),
            ..Default::default()
        };
        assert_eq!(
            run(&server, &input(&dir), cp, &mut Recorder::default())
                .await
                .unwrap()
                .uri,
            "at://landed"
        );
    }

    #[tokio::test]
    async fn failures_map_to_publish_errors() {
        let dir = tempfile::tempdir().unwrap();
        let with_blob = Checkpoint {
            rkey: Some("3kx0000000000".into()),
            blob: Some(blob()),
            ..Default::default()
        };

        let server = MockServer::start().await;
        mount_record_missing(&server).await;
        Mock::given(path("/xrpc/com.atproto.repo.createRecord"))
            .respond_with(ResponseTemplate::new(401).set_body_json(json!({"error":"InvalidToken"})))
            .mount(&server)
            .await;
        assert_eq!(
            run(&server, &input(&dir), with_blob.clone(), &mut Recorder::default()).await,
            Err(PublishError::NeedsReauth)
        );

        let server = MockServer::start().await;
        Mock::given(path("/xrpc/com.atproto.server.getServiceAuth"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token":"svc"})))
            .mount(&server)
            .await;
        mount_record_missing(&server).await;
        Mock::given(path("/xrpc/app.bsky.video.uploadVideo"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"jobStatus":{"jobId":"j","state":"JOB_STATE_CREATED"}})),
            )
            .mount(&server)
            .await;
        Mock::given(path("/xrpc/app.bsky.video.getJobStatus"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"jobStatus":{"jobId":"j","state":"JOB_STATE_FAILED","error":"bad codec"}})),
            )
            .mount(&server)
            .await;
        let r = run(&server, &input(&dir), Checkpoint::default(), &mut Recorder::default()).await;
        assert_eq!(r, Err(PublishError::RemoteProcessingFailed("bad codec".into())));
    }

    #[tokio::test]
    async fn slow_remote_processing_times_out_as_transient() {
        let server = MockServer::start().await;
        mount_record_missing(&server).await;
        Mock::given(path("/xrpc/app.bsky.video.getJobStatus"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"jobStatus":{"jobId":"j","state":"JOB_STATE_ENCODING"}})),
            )
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let cp = Checkpoint {
            rkey: Some("3kx0000000000".into()),
            upload_job_id: Some("j".into()),
            ..Default::default()
        };
        assert!(matches!(
            run(&server, &input(&dir), cp, &mut Recorder::default()).await,
            Err(PublishError::Transient(_))
        ));
    }

    #[tokio::test]
    async fn checkpoint_write_failure_stops_before_remote_calls() {
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let mut rec = Recorder {
            fail_on: Some(0),
            ..Default::default()
        };
        assert!(run(&server, &input(&dir), Checkpoint::default(), &mut rec)
            .await
            .is_err());
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}
