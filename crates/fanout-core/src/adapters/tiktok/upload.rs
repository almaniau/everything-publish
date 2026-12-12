//! Upload a video to the user's TikTok inbox as a draft (Content Posting API, `FILE_UPLOAD`).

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
        assert_eq!(plan(4 * MB, 10 * MB), ChunkPlan { chunk_size: 4 * MB, total_chunks: 1 });
        assert_eq!(plan(5 * MB, 10 * MB), ChunkPlan { chunk_size: 5 * MB, total_chunks: 1 });
        assert_eq!(plan(64 * MB, 10 * MB), ChunkPlan { chunk_size: 10 * MB, total_chunks: 6 });
        assert_eq!(plan(200 * MB, 10 * MB), ChunkPlan { chunk_size: 10 * MB, total_chunks: 20 });
        // Preferred sizes are clamped to 5..=64 MB.
        assert_eq!(plan(100 * MB, MB), ChunkPlan { chunk_size: 5 * MB, total_chunks: 20 });
        assert_eq!(plan(300 * MB, 100 * MB), ChunkPlan { chunk_size: 64 * MB, total_chunks: 4 });
        // The last chunk takes the remainder and stays under 128 MB.
        let p = plan(4 * 1024 * MB, 64 * MB);
        assert_eq!(p.total_chunks, 64);
        assert!(4 * 1024 * MB - (p.total_chunks - 1) * p.chunk_size <= 128 * MB);
        assert!(chunk_plan(0, 10 * MB).is_err());
        assert!(chunk_plan(4 * 1024 * MB + 1, 10 * MB).is_err());
    }

    #[test]
    fn chunk_ranges_cover_the_file_exactly() {
        let p = ChunkPlan { chunk_size: 10, total_chunks: 3 };
        assert_eq!(p.ranges(35), vec![(0, 9), (10, 19), (20, 34)]);
        let one = ChunkPlan { chunk_size: 7, total_chunks: 1 };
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
        let range = |i: usize| puts[i].headers.get("content-range").unwrap().to_str().unwrap().to_owned();
        assert_eq!(puts.len(), 2);
        assert_eq!(range(0), "bytes 0-999/2500");
        assert_eq!(range(1), "bytes 1000-2499/2500");
        assert_eq!(puts[1].body.len(), 1_500);
        assert_eq!(puts[0].headers.get("content-type").unwrap(), "video/mp4");
        assert!(puts[0].headers.get("authorization").is_none(), "upload URL is pre-signed");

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
        let sent = publish(&reqwest::Client::new(), &f.endpoints, &access(), &input(&f), cp, &poll(), &mut Sink::default())
            .await
            .unwrap();
        assert_eq!(sent.publish_id, "v_inbox_file~1");
        let reqs = f.server.received_requests().await.unwrap();
        assert!(reqs.iter().all(|r| r.url.path() == "/v2/post/publish/status/fetch/"), "no second draft");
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
        let sent = publish(&reqwest::Client::new(), &f.endpoints, &access(), &input(&f), cp, &poll(), &mut Sink::default())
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
        let e = publish(&reqwest::Client::new(), &f.endpoints, &access(), &input(&f), cp, &poll(), &mut Sink::default())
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
        assert!(f.server.received_requests().await.unwrap().iter().all(|r| r.method.as_str() != "PUT"));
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
        assert_eq!(map_error(StatusCode::UNAUTHORIZED, &body("access_token_invalid")), PublishError::NeedsReauth);
        assert_eq!(map_error(StatusCode::FORBIDDEN, &body("scope_not_authorized")), PublishError::NeedsReauth);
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
