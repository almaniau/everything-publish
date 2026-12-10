//! Bluesky XRPC calls used for publishing, with error normalization.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::HeaderMap;
use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use url::Url;

use crate::adapters::PublishError;
use crate::oauth::dpop::{DpopKey, NonceStore};
use crate::oauth::http::{dpop_send_full, get_json, read_json, Body, HttpError};
use crate::secrets::SecretString;

pub const POST_COLLECTION: &str = "app.bsky.feed.post";
pub const UPLOAD_TIMEOUT: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone)]
pub struct Endpoints {
    pub video_service: Url,
    /// Tests only: admit `http://127.0.0.1`.
    pub allow_insecure: bool,
}

impl Default for Endpoints {
    fn default() -> Self {
        #[allow(clippy::expect_used)]
        Self {
            video_service: Url::parse("https://video.bsky.app").expect("static url"),
            allow_insecure: false,
        }
    }
}

/// An authenticated account session (DPoP-bound access token).
#[derive(Debug, Clone)]
pub struct Session {
    pub did: String,
    pub pds: Url,
    pub access: SecretString,
    pub dpop: Arc<DpopKey>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum VideoJobState {
    Processing { progress: Option<u8> },
    Completed { blob: Value },
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoJob {
    pub job_id: String,
    pub state: VideoJobState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordRef {
    pub uri: String,
    pub cid: String,
}

pub struct Api<'a> {
    pub http: &'a Client,
    pub nonces: &'a NonceStore,
    pub endpoints: &'a Endpoints,
}

/// `did:web` of the PDS host: the audience for service auth used by the video service.
pub fn pds_service_did(pds: &Url) -> String {
    let host = pds.host_str().unwrap_or_default();
    match pds.port() {
        Some(port) => format!("did:web:{host}%3A{port}"),
        None => format!("did:web:{host}"),
    }
}

fn xrpc_message(body: &Value) -> String {
    let error = body.get("error").and_then(Value::as_str);
    let message = body.get("message").and_then(Value::as_str);
    match (error, message) {
        (_, Some(m)) => m.to_owned(),
        (Some(e), None) => e.to_owned(),
        (None, None) => "request rejected".to_owned(),
    }
}

fn retry_after(headers: &HeaderMap) -> Option<u64> {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<i64>().ok())
    };
    if let Some(secs) = header("retry-after") {
        return u64::try_from(secs).ok();
    }
    let reset = header("ratelimit-reset")?;
    u64::try_from((reset - time::OffsetDateTime::now_utc().unix_timestamp()).max(0)).ok()
}

/// Normalize an XRPC failure.
pub fn map_error(status: StatusCode, headers: &HeaderMap, body: &Value) -> PublishError {
    match status.as_u16() {
        401 => PublishError::NeedsReauth,
        429 => PublishError::RateLimited {
            retry_after_secs: retry_after(headers),
        },
        500..=599 => PublishError::Transient(format!("Bluesky server error ({status})")),
        400..=499 => PublishError::Validation(format!("Bluesky rejected the request: {}", xrpc_message(body))),
        _ => PublishError::Transient(format!("unexpected response ({status})")),
    }
}

fn from_http(e: HttpError) -> PublishError {
    PublishError::Transient(e.to_string())
}

fn xrpc(base: &Url, method: &str) -> Url {
    let mut u = base.clone();
    u.set_path(&format!("/xrpc/{method}"));
    u.set_query(None);
    u
}

fn parse_job(body: &Value) -> Option<VideoJob> {
    let js = body.get("jobStatus").unwrap_or(body);
    let job_id = js.get("jobId").and_then(Value::as_str)?.to_owned();
    let state = match js.get("state").and_then(Value::as_str) {
        Some("JOB_STATE_COMPLETED") => match js.get("blob") {
            Some(blob) if blob.is_object() => VideoJobState::Completed { blob: blob.clone() },
            _ => VideoJobState::Processing { progress: Some(100) },
        },
        Some("JOB_STATE_FAILED") => VideoJobState::Failed(
            js.get("error")
                .or_else(|| js.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("unknown error")
                .to_owned(),
        ),
        _ => VideoJobState::Processing {
            progress: js
                .get("progress")
                .and_then(Value::as_u64)
                .and_then(|p| u8::try_from(p.min(100)).ok()),
        },
    };
    Some(VideoJob { job_id, state })
}

fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        Some("mpg" | "mpeg") => "video/mpeg",
        _ => "video/mp4",
    }
}

fn record_ref(body: &Value) -> Option<RecordRef> {
    Some(RecordRef {
        uri: body.get("uri").and_then(Value::as_str)?.to_owned(),
        cid: body.get("cid").and_then(Value::as_str).unwrap_or_default().to_owned(),
    })
}

impl Api<'_> {
    pub async fn service_auth(&self, s: &Session, aud: &str, lxm: &str) -> Result<SecretString, PublishError> {
        let mut url = xrpc(&s.pds, "com.atproto.server.getServiceAuth");
        let exp = time::OffsetDateTime::now_utc().unix_timestamp() + 30 * 60;
        url.query_pairs_mut()
            .append_pair("aud", aud)
            .append_pair("lxm", lxm)
            .append_pair("exp", &exp.to_string());
        let (status, headers, body) = dpop_send_full(
            self.http,
            &s.dpop,
            self.nonces,
            Method::GET,
            &url,
            Some(&s.access),
            &Body::Empty,
        )
        .await
        .map_err(from_http)?;
        match body.get("token").and_then(Value::as_str) {
            Some(t) if status.is_success() => Ok(SecretString::new(t)),
            _ => Err(map_error(status, &headers, &body)),
        }
    }

    pub async fn upload_video(
        &self,
        token: &SecretString,
        did: &str,
        path: &Path,
        name: &str,
    ) -> Result<VideoJob, PublishError> {
        let mut url = xrpc(&self.endpoints.video_service, "app.bsky.video.uploadVideo");
        url.query_pairs_mut().append_pair("did", did).append_pair("name", name);
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|e| PublishError::Validation(format!("Cannot read the video file: {e}")))?;
        let len = file
            .metadata()
            .await
            .map_err(|e| PublishError::Validation(format!("Cannot read the video file: {e}")))?
            .len();
        let resp = self
            .http
            .post(url)
            .bearer_auth(token.expose())
            .header("content-type", content_type(path))
            .header("content-length", len)
            .timeout(UPLOAD_TIMEOUT)
            .body(reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file)))
            .send()
            .await
            .map_err(|e| {
                PublishError::Transient(format!(
                    "upload interrupted: {}",
                    if e.is_timeout() { "timed out" } else { "network error" }
                ))
            })?;
        let (status, headers) = (resp.status(), resp.headers().clone());
        let body = read_json(resp).await.map_err(from_http)?;
        match parse_job(&body) {
            Some(job) if status.is_success() || status == StatusCode::CONFLICT => Ok(job),
            _ => Err(map_error(status, &headers, &body)),
        }
    }

    pub async fn job_status(&self, job_id: &str) -> Result<VideoJob, PublishError> {
        let mut url = xrpc(&self.endpoints.video_service, "app.bsky.video.getJobStatus");
        url.query_pairs_mut().append_pair("jobId", job_id);
        let (status, body) = get_json(self.http, &url).await.map_err(from_http)?;
        match parse_job(&body) {
            Some(job) if status.is_success() => Ok(job),
            _ => Err(map_error(status, &HeaderMap::new(), &body)),
        }
    }

    pub async fn create_post(&self, s: &Session, rkey: &str, record: &Value) -> Result<RecordRef, PublishError> {
        let url = xrpc(&s.pds, "com.atproto.repo.createRecord");
        let body =
            json!({ "repo": s.did, "collection": POST_COLLECTION, "rkey": rkey, "validate": true, "record": record });
        let (status, headers, resp) = dpop_send_full(
            self.http,
            &s.dpop,
            self.nonces,
            Method::POST,
            &url,
            Some(&s.access),
            &Body::Json(body),
        )
        .await
        .map_err(from_http)?;
        match record_ref(&resp) {
            Some(r) if status.is_success() => Ok(r),
            _ => Err(map_error(status, &headers, &resp)),
        }
    }

    pub async fn get_post(&self, s: &Session, rkey: &str) -> Result<Option<RecordRef>, PublishError> {
        let mut url = xrpc(&s.pds, "com.atproto.repo.getRecord");
        url.query_pairs_mut()
            .append_pair("repo", &s.did)
            .append_pair("collection", POST_COLLECTION)
            .append_pair("rkey", rkey);
        let (status, body) = get_json(self.http, &url).await.map_err(from_http)?;
        if status.is_success() {
            return record_ref(&body)
                .map(Some)
                .ok_or_else(|| PublishError::Transient("malformed record response".into()));
        }
        let not_found =
            status == StatusCode::NOT_FOUND || body.get("error").and_then(Value::as_str) == Some("RecordNotFound");
        if not_found {
            Ok(None)
        } else {
            Err(map_error(status, &HeaderMap::new(), &body))
        }
    }
}

#[cfg(test)]
pub(crate) mod test_util {
    use super::*;
    use wiremock::MockServer;

    pub const DID: &str = "did:plc:alice123";

    pub fn endpoints(server: &MockServer) -> Endpoints {
        Endpoints {
            video_service: Url::parse(&server.uri()).unwrap(),
            allow_insecure: true,
        }
    }

    pub fn session(server: &MockServer) -> Session {
        Session {
            did: DID.into(),
            pds: Url::parse(&server.uri()).unwrap(),
            access: SecretString::new("access-1"),
            dpop: Arc::new(DpopKey::generate()),
        }
    }

    pub fn blob() -> Value {
        json!({"$type":"blob","ref":{"$link":"bafkreivideo"},"mimeType":"video/mp4","size":2048})
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::*;
    use super::*;
    use crate::oauth::http::client;
    use reqwest::header::HeaderValue;
    use wiremock::matchers::{body_partial_json, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn api<'a>(http: &'a Client, nonces: &'a NonceStore, endpoints: &'a Endpoints) -> Api<'a> {
        Api {
            http,
            nonces,
            endpoints,
        }
    }

    #[test]
    fn service_did_encodes_port() {
        assert_eq!(
            pds_service_did(&Url::parse("https://morel.us-east.host.bsky.network").unwrap()),
            "did:web:morel.us-east.host.bsky.network"
        );
        assert_eq!(
            pds_service_did(&Url::parse("http://127.0.0.1:8080/").unwrap()),
            "did:web:127.0.0.1%3A8080"
        );
    }

    #[test]
    fn errors_are_normalized() {
        let none = HeaderMap::new();
        let e = |status: u16, body: Value| map_error(StatusCode::from_u16(status).unwrap(), &none, &body);
        assert_eq!(e(401, json!({"error":"ExpiredToken"})), PublishError::NeedsReauth);
        assert_eq!(e(401, json!({"error":"InvalidToken"})), PublishError::NeedsReauth);
        assert!(
            matches!(e(400, json!({"error":"InvalidRequest","message":"bad text"})), PublishError::Validation(m) if m.contains("bad text"))
        );
        assert!(matches!(e(500, json!(null)), PublishError::Transient(_)));
        assert!(matches!(e(503, json!(null)), PublishError::Transient(_)));
        assert!(matches!(
            e(403, json!({"error":"Forbidden"})),
            PublishError::Validation(_)
        ));

        let mut retry = HeaderMap::new();
        retry.insert("retry-after", HeaderValue::from_static("120"));
        assert_eq!(
            map_error(StatusCode::TOO_MANY_REQUESTS, &retry, &json!({})),
            PublishError::RateLimited {
                retry_after_secs: Some(120)
            }
        );
        let mut reset = HeaderMap::new();
        let at = time::OffsetDateTime::now_utc().unix_timestamp() + 300;
        reset.insert("ratelimit-reset", HeaderValue::from_str(&at.to_string()).unwrap());
        match map_error(StatusCode::TOO_MANY_REQUESTS, &reset, &json!({})) {
            PublishError::RateLimited {
                retry_after_secs: Some(s),
            } => assert!((295..=300).contains(&s), "{s}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            map_error(StatusCode::TOO_MANY_REQUESTS, &none, &json!({})),
            PublishError::RateLimited { retry_after_secs: None }
        );
    }

    #[tokio::test]
    async fn service_auth_requests_scoped_token_with_dpop() {
        let server = MockServer::start().await;
        let aud = pds_service_did(&Url::parse(&server.uri()).unwrap());
        Mock::given(method("GET"))
            .and(path("/xrpc/com.atproto.server.getServiceAuth"))
            .and(query_param("aud", aud.as_str()))
            .and(query_param("lxm", "com.atproto.repo.uploadBlob"))
            .and(header("authorization", "DPoP access-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"token":"svc-1"})))
            .expect(1)
            .mount(&server)
            .await;
        let (http, nonces, ep) = (client(), NonceStore::default(), endpoints(&server));
        let t = api(&http, &nonces, &ep)
            .service_auth(&session(&server), &aud, "com.atproto.repo.uploadBlob")
            .await
            .unwrap();
        assert_eq!(t.expose(), "svc-1");
        let req = &server.received_requests().await.unwrap()[0];
        let exp: i64 = req
            .url
            .query_pairs()
            .find(|(k, _)| k == "exp")
            .unwrap()
            .1
            .parse()
            .unwrap();
        let ahead = exp - time::OffsetDateTime::now_utc().unix_timestamp();
        assert!((1700..=1800).contains(&ahead), "{ahead}");
    }

    #[tokio::test]
    async fn uploads_video_file_with_service_token() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/xrpc/app.bsky.video.uploadVideo"))
            .and(query_param("did", DID))
            .and(query_param("name", "3kabc.mp4"))
            .and(header("authorization", "Bearer svc-1"))
            .and(header("content-type", "video/mp4"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"jobStatus":{"jobId":"job-1","did":DID,"state":"JOB_STATE_CREATED"}})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("clip.mp4");
        std::fs::write(&file, vec![7u8; 4096]).unwrap();
        let (http, nonces, ep) = (client(), NonceStore::default(), endpoints(&server));
        let job = api(&http, &nonces, &ep)
            .upload_video(&SecretString::new("svc-1"), DID, &file, "3kabc.mp4")
            .await
            .unwrap();
        assert_eq!(
            job,
            VideoJob {
                job_id: "job-1".into(),
                state: VideoJobState::Processing { progress: None }
            }
        );
        assert_eq!(server.received_requests().await.unwrap()[0].body.len(), 4096);
    }

    #[tokio::test]
    async fn already_uploaded_video_reuses_existing_job() {
        let server = MockServer::start().await;
        Mock::given(path("/xrpc/app.bsky.video.uploadVideo"))
            .respond_with(ResponseTemplate::new(409).set_body_json(
                json!({"error":"already_exists","message":"Video already processed","jobId":"job-old","did":DID,"state":"JOB_STATE_COMPLETED"}),
            ))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("clip.mov");
        std::fs::write(&file, b"x").unwrap();
        let (http, nonces, ep) = (client(), NonceStore::default(), endpoints(&server));
        let job = api(&http, &nonces, &ep)
            .upload_video(&SecretString::new("t"), DID, &file, "k.mov")
            .await
            .unwrap();
        assert_eq!(job.job_id, "job-old");
    }

    #[tokio::test]
    async fn job_status_states() {
        let server = MockServer::start().await;
        for (id, status) in [
            ("p", json!({"jobId":"p","state":"JOB_STATE_ENCODING","progress":42})),
            ("c", json!({"jobId":"c","state":"JOB_STATE_COMPLETED","blob":blob()})),
            (
                "f",
                json!({"jobId":"f","state":"JOB_STATE_FAILED","error":"unsupported codec"}),
            ),
        ] {
            Mock::given(path("/xrpc/app.bsky.video.getJobStatus"))
                .and(query_param("jobId", id))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "jobStatus": status })))
                .mount(&server)
                .await;
        }
        let (http, nonces, ep) = (client(), NonceStore::default(), endpoints(&server));
        let a = api(&http, &nonces, &ep);
        assert_eq!(
            a.job_status("p").await.unwrap().state,
            VideoJobState::Processing { progress: Some(42) }
        );
        assert_eq!(
            a.job_status("c").await.unwrap().state,
            VideoJobState::Completed { blob: blob() }
        );
        assert_eq!(
            a.job_status("f").await.unwrap().state,
            VideoJobState::Failed("unsupported codec".into())
        );
    }

    #[tokio::test]
    async fn creates_post_with_fixed_rkey() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/xrpc/com.atproto.repo.createRecord"))
            .and(header("authorization", "DPoP access-1"))
            .and(body_partial_json(
                json!({"repo":DID,"collection":POST_COLLECTION,"rkey":"3kabc","validate":true,"record":{"text":"hi"}}),
            ))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"uri":format!("at://{DID}/app.bsky.feed.post/3kabc"),"cid":"bafyc"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let (http, nonces, ep) = (client(), NonceStore::default(), endpoints(&server));
        let r = api(&http, &nonces, &ep)
            .create_post(&session(&server), "3kabc", &json!({"text":"hi"}))
            .await
            .unwrap();
        assert_eq!(r.cid, "bafyc");
    }

    #[tokio::test]
    async fn get_post_distinguishes_missing_from_errors() {
        let server = MockServer::start().await;
        Mock::given(path("/xrpc/com.atproto.repo.getRecord"))
            .and(query_param("rkey", "there"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"uri":"at://x/y/there","cid":"c1","value":{}})),
            )
            .mount(&server)
            .await;
        Mock::given(path("/xrpc/com.atproto.repo.getRecord"))
            .and(query_param("rkey", "gone"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error":"RecordNotFound"})))
            .mount(&server)
            .await;
        Mock::given(path("/xrpc/com.atproto.repo.getRecord"))
            .and(query_param("rkey", "boom"))
            .respond_with(ResponseTemplate::new(502))
            .mount(&server)
            .await;
        let (http, nonces, ep) = (client(), NonceStore::default(), endpoints(&server));
        let (a, s) = (api(&http, &nonces, &ep), session(&server));
        assert_eq!(a.get_post(&s, "there").await.unwrap().unwrap().cid, "c1");
        assert_eq!(a.get_post(&s, "gone").await.unwrap(), None);
        assert!(matches!(a.get_post(&s, "boom").await, Err(PublishError::Transient(_))));
    }
}
