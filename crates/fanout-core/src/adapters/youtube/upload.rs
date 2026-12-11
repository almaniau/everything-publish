//! Resumable upload (YouTube Data API v3 `videos.insert`, `uploadType=resumable`).
//!
//! The session URI is persisted before any bytes are sent. After a crash or a network drop,
//! a `PUT` with `Content-Range: bytes */N` asks YouTube how much it has, or returns the
//! finished video, so a job never uploads (or publishes) the same video twice.

use std::path::Path;

use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Endpoints;
use crate::adapters::{Phase, PublishError};
use crate::secrets::SecretString;

/// 8 MiB. Every chunk except the last must be a multiple of 256 KiB.
pub const CHUNK_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub session_uri: Option<String>,
    pub video_id: Option<String>,
    /// Privacy YouTube actually applied, which can differ from the request.
    pub privacy: Option<String>,
}

pub trait Progress {
    fn checkpoint(&mut self, phase: Phase, cp: &Checkpoint) -> Result<(), PublishError>;
    fn progress(&mut self, pct: u8);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uploaded {
    pub video_id: String,
    pub privacy: String,
}

pub struct UploadInput<'a> {
    pub path: &'a Path,
    /// `videos.insert` resource from `metadata::upload_body`.
    pub body: &'a Value,
    pub chunk_bytes: usize,
}

/// Upload (or resume uploading) the file and return the created video.
pub async fn publish(
    http: &Client,
    endpoints: &Endpoints,
    access: &SecretString,
    input: &UploadInput<'_>,
    checkpoint: Checkpoint,
    sink: &mut dyn Progress,
) -> Result<Uploaded, PublishError> {
    let _ = (http, endpoints, access, input, checkpoint, sink);
    todo!("publish")
}

/// Map a YouTube error response to a retry decision.
pub fn map_error(status: StatusCode, body: &Value) -> PublishError {
    let _ = (status, body);
    todo!("map_error")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const TOTAL: usize = 600_000;
    const CHUNK: usize = 262_144;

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
        body: Value,
    }

    async fn fx() -> Fx {
        let server = MockServer::start().await;
        let endpoints = Endpoints::local(&server.uri());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("clip.mp4");
        std::fs::write(&file, vec![7u8; TOTAL]).unwrap();
        Fx {
            server,
            endpoints,
            _dir: dir,
            file,
            body: json!({"snippet": {"title": "t"}, "status": {"privacyStatus": "public"}}),
        }
    }

    fn session(f: &Fx) -> String {
        format!("{}/upload/session/abc", f.server.uri())
    }

    fn video(privacy: &str) -> Value {
        json!({"id": "vid123", "status": {"privacyStatus": privacy, "uploadStatus": "uploaded"}})
    }

    fn range(start: usize, end: usize) -> String {
        format!("bytes {start}-{end}/{TOTAL}")
    }

    async fn mount_start(f: &Fx) {
        Mock::given(method("POST"))
            .and(path("/upload/youtube/v3/videos"))
            .and(query_param("uploadType", "resumable"))
            .and(query_param("part", "snippet,status"))
            .and(header("authorization", "Bearer tok"))
            .and(header("x-upload-content-length", TOTAL.to_string().as_str()))
            .respond_with(ResponseTemplate::new(200).insert_header("location", session(f).as_str()))
            .expect(1)
            .mount(&f.server)
            .await;
    }

    async fn mount_chunks(f: &Fx, from: usize, privacy: &str) {
        let mut start = from;
        while start < TOTAL {
            let end = (start + CHUNK).min(TOTAL) - 1;
            let resp = if end + 1 == TOTAL {
                ResponseTemplate::new(200).set_body_json(video(privacy))
            } else {
                ResponseTemplate::new(308).insert_header("range", format!("bytes=0-{end}").as_str())
            };
            Mock::given(method("PUT"))
                .and(path("/upload/session/abc"))
                .and(header("content-range", range(start, end).as_str()))
                .respond_with(resp)
                .expect(1)
                .mount(&f.server)
                .await;
            start = end + 1;
        }
    }

    async fn run(f: &Fx, cp: Checkpoint, sink: &mut Sink) -> Result<Uploaded, PublishError> {
        let input = UploadInput {
            path: &f.file,
            body: &f.body,
            chunk_bytes: CHUNK,
        };
        publish(
            &crate::oauth::http::client(),
            &f.endpoints,
            &SecretString::new("tok"),
            &input,
            cp,
            sink,
        )
        .await
    }

    #[tokio::test]
    async fn uploads_in_chunks_after_persisting_the_session() {
        let f = fx().await;
        mount_start(&f).await;
        mount_chunks(&f, 0, "public").await;
        let mut sink = Sink::default();
        let up = run(&f, Checkpoint::default(), &mut sink).await.unwrap();
        assert_eq!(
            up,
            Uploaded {
                video_id: "vid123".into(),
                privacy: "public".into()
            }
        );
        let (phase, first) = &sink.saved[0];
        assert_eq!(*phase, Phase::Uploading);
        assert_eq!(first.session_uri.as_deref(), Some(session(&f).as_str()));
        assert!(first.video_id.is_none(), "session saved before any bytes");
        let (_, last) = sink.saved.last().unwrap();
        assert_eq!(last.video_id.as_deref(), Some("vid123"));
        assert_eq!(last.privacy.as_deref(), Some("public"));
        assert_eq!(sink.pct.last(), Some(&100));
        assert!(sink.pct.windows(2).all(|w| w[0] <= w[1]), "{:?}", sink.pct);
    }

    #[tokio::test]
    async fn resumes_from_the_offset_youtube_confirms() {
        let f = fx().await;
        Mock::given(method("PUT"))
            .and(path("/upload/session/abc"))
            .and(header("content-range", format!("bytes */{TOTAL}").as_str()))
            .respond_with(ResponseTemplate::new(308).insert_header("range", format!("bytes=0-{}", CHUNK - 1).as_str()))
            .expect(1)
            .mount(&f.server)
            .await;
        mount_chunks(&f, CHUNK, "public").await;
        let cp = Checkpoint {
            session_uri: Some(session(&f)),
            ..Checkpoint::default()
        };
        let up = run(&f, cp, &mut Sink::default()).await.unwrap();
        assert_eq!(up.video_id, "vid123");
        let starts = f
            .server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.method.as_str() == "POST")
            .count();
        assert_eq!(starts, 0, "no new session when resuming");
    }

    #[tokio::test]
    async fn a_session_that_already_finished_is_not_uploaded_again() {
        let f = fx().await;
        Mock::given(method("PUT"))
            .and(header("content-range", format!("bytes */{TOTAL}").as_str()))
            .respond_with(ResponseTemplate::new(201).set_body_json(video("private")))
            .expect(1)
            .mount(&f.server)
            .await;
        let cp = Checkpoint {
            session_uri: Some(session(&f)),
            ..Checkpoint::default()
        };
        let up = run(&f, cp, &mut Sink::default()).await.unwrap();
        assert_eq!(up.privacy, "private");
        assert_eq!(f.server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_recorded_video_returns_without_network() {
        let f = fx().await;
        let cp = Checkpoint {
            session_uri: Some(session(&f)),
            video_id: Some("done1".into()),
            privacy: Some("unlisted".into()),
        };
        let up = run(&f, cp, &mut Sink::default()).await.unwrap();
        assert_eq!(up.video_id, "done1");
        assert!(f.server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_expired_session_starts_a_new_one() {
        let f = fx().await;
        Mock::given(method("PUT"))
            .and(header("content-range", format!("bytes */{TOTAL}").as_str()))
            .respond_with(ResponseTemplate::new(404))
            .expect(1)
            .mount(&f.server)
            .await;
        mount_start(&f).await;
        mount_chunks(&f, 0, "public").await;
        let cp = Checkpoint {
            session_uri: Some(format!("{}/upload/session/old", f.server.uri())),
            ..Checkpoint::default()
        };
        assert_eq!(run(&f, cp, &mut Sink::default()).await.unwrap().video_id, "vid123");
    }

    #[tokio::test]
    async fn a_session_uri_on_another_host_is_refused() {
        let f = fx().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200).insert_header("location", "https://evil.example/upload/session/abc"),
            )
            .mount(&f.server)
            .await;
        let r = run(&f, Checkpoint::default(), &mut Sink::default()).await;
        assert!(matches!(r, Err(PublishError::Transient(_))), "{r:?}");
        assert_eq!(
            f.server.received_requests().await.unwrap().len(),
            1,
            "nothing sent to the other host"
        );
    }

    #[tokio::test]
    async fn a_server_error_mid_upload_keeps_the_session_for_retry() {
        let f = fx().await;
        mount_start(&f).await;
        Mock::given(method("PUT"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&f.server)
            .await;
        let mut sink = Sink::default();
        let r = run(&f, Checkpoint::default(), &mut sink).await;
        assert!(matches!(r, Err(PublishError::Transient(_))), "{r:?}");
        assert!(sink.saved[0].1.session_uri.is_some());
    }

    fn google_error(reason: &str, message: &str) -> Value {
        json!({"error": {"code": 403, "message": message, "errors": [{"reason": reason, "message": message}]}})
    }

    #[test]
    fn errors_map_to_retry_decisions() {
        let e = map_error(StatusCode::FORBIDDEN, &google_error("quotaExceeded", "quota"));
        assert!(
            matches!(&e, PublishError::QuotaExhausted(m) if m.contains("midnight Pacific")),
            "{e:?}"
        );
        assert!(matches!(
            map_error(StatusCode::BAD_REQUEST, &google_error("uploadLimitExceeded", "x")),
            PublishError::QuotaExhausted(_)
        ));
        assert_eq!(
            map_error(StatusCode::UNAUTHORIZED, &Value::Null),
            PublishError::NeedsReauth
        );
        assert_eq!(
            map_error(StatusCode::FORBIDDEN, &google_error("insufficientPermissions", "x")),
            PublishError::NeedsReauth
        );
        let e = map_error(StatusCode::UNAUTHORIZED, &google_error("youtubeSignupRequired", "x"));
        assert!(
            matches!(&e, PublishError::Validation(m) if m.contains("channel")),
            "{e:?}"
        );
        let e = map_error(
            StatusCode::BAD_REQUEST,
            &google_error("invalidTitle", "The title is invalid."),
        );
        assert!(
            matches!(&e, PublishError::Validation(m) if m.contains("The title is invalid.")),
            "{e:?}"
        );
        assert!(matches!(
            map_error(StatusCode::TOO_MANY_REQUESTS, &Value::Null),
            PublishError::RateLimited { .. }
        ));
        assert!(matches!(
            map_error(StatusCode::BAD_GATEWAY, &Value::Null),
            PublishError::Transient(_)
        ));
        let long = "x".repeat(1000);
        let e = map_error(StatusCode::BAD_REQUEST, &google_error("badRequest", &long));
        assert!(e.to_string().len() < 400, "Google messages are truncated");
    }
}
