//! HTTP plumbing shared by OAuth flows and platform APIs: one hardened `reqwest` client,
//! the https-only endpoint policy, bounded JSON reads, and DPoP-signed requests with a
//! single automatic retry when the server demands a fresh nonce.

use std::time::Duration;

use reqwest::header::HeaderMap;
use reqwest::{Client, Method, Response, StatusCode};
use serde_json::Value;
use url::Url;

use super::dpop::{needs_nonce_retry, DpopKey, NonceStore};
use crate::secrets::SecretString;

/// Re-exported so the app shell needs no direct reqwest dependency.
pub use reqwest::Client as HttpClient;

pub const MAX_JSON_BYTES: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum HttpError {
    #[error("could not reach {0}")]
    Network(String),
    #[error("{0}")]
    Protocol(String),
}

/// The app-wide client: no redirects (OAuth endpoints must answer directly), bounded timeouts.
pub fn client() -> Client {
    #[allow(clippy::expect_used)]
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("Fanout/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("static client configuration is valid")
}

/// Endpoints must be `https://` without credentials. `allow_insecure` admits `http://127.0.0.1`
/// for tests against local mock servers only.
pub fn check_endpoint(raw: &str, allow_insecure: bool) -> Result<Url, HttpError> {
    let bad = || HttpError::Protocol(format!("endpoint is not a secure https:// URL: {raw}"));
    let url = Url::parse(raw).map_err(|_| bad())?;
    if !url.username().is_empty() || url.password().is_some() || url.host_str().is_none() {
        return Err(bad());
    }
    match url.scheme() {
        "https" => Ok(url),
        "http" if allow_insecure && url.host_str() == Some("127.0.0.1") => Ok(url),
        _ => Err(bad()),
    }
}

fn network(url: &Url, e: &reqwest::Error) -> HttpError {
    let host = url.host_str().unwrap_or("the server");
    if e.is_timeout() {
        HttpError::Network(format!("{host} (timed out)"))
    } else {
        HttpError::Network(host.to_owned())
    }
}

/// Read a JSON body of at most [`MAX_JSON_BYTES`].
/// An empty body reads as `null`. Bodies are read incrementally so an oversized response is
/// cut off without being buffered whole.
pub async fn read_json(mut resp: Response) -> Result<Value, HttpError> {
    let too_big = || HttpError::Protocol("response too large".into());
    if resp.content_length().is_some_and(|n| n > MAX_JSON_BYTES as u64) {
        return Err(too_big());
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| HttpError::Network(e.to_string()))? {
        if buf.len() + chunk.len() > MAX_JSON_BYTES {
            return Err(too_big());
        }
        buf.extend_from_slice(&chunk);
    }
    if buf.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&buf).map_err(|_| HttpError::Protocol("response was not valid JSON".into()))
}

pub async fn get_json(http: &Client, url: &Url) -> Result<(StatusCode, Value), HttpError> {
    let resp = http
        .get(url.clone())
        .header("accept", "application/json")
        .send()
        .await
        .map_err(|e| network(url, &e))?;
    let status = resp.status();
    Ok((status, read_json(resp).await?))
}

#[derive(Debug, Clone)]
pub enum Body {
    Empty,
    Form(Vec<(String, String)>),
    Json(Value),
}

/// Send a DPoP-bound request. With `access_token`, sends `Authorization: DPoP <token>` and the
/// `ath` claim. Retries once if the server answers `use_dpop_nonce`. Every response updates
/// the nonce store.
pub async fn dpop_send(
    http: &Client,
    key: &DpopKey,
    nonces: &NonceStore,
    method: Method,
    url: &Url,
    access_token: Option<&SecretString>,
    body: &Body,
) -> Result<(StatusCode, Value), HttpError> {
    let (status, _, json) = dpop_send_full(http, key, nonces, method, url, access_token, body).await?;
    Ok((status, json))
}

/// [`dpop_send`] that also returns the response headers (rate-limit hints).
pub async fn dpop_send_full(
    http: &Client,
    key: &DpopKey,
    nonces: &NonceStore,
    method: Method,
    url: &Url,
    access_token: Option<&SecretString>,
    body: &Body,
) -> Result<(StatusCode, HeaderMap, Value), HttpError> {
    let mut retried = false;
    loop {
        let nonce = nonces.get(url);
        let token = access_token.map(SecretString::expose);
        let proof = key.proof(method.as_str(), url, nonce.as_deref(), token);
        let mut req = http
            .request(method.clone(), url.clone())
            .header("dpop", proof)
            .header("accept", "application/json");
        if let Some(t) = token {
            req = req.header("authorization", format!("DPoP {t}"));
        }
        req = match body {
            Body::Empty => req,
            Body::Form(pairs) => req.form(pairs),
            Body::Json(v) => req.json(v),
        };
        let resp = req.send().await.map_err(|e| network(url, &e))?;
        let status = resp.status();
        let headers = resp.headers().clone();
        nonces.update(url, &headers);
        let json = read_json(resp).await?;
        let body_bytes = serde_json::to_vec(&json).unwrap_or_default();
        if !retried && needs_nonce_retry(status.as_u16(), &headers, &body_bytes) {
            retried = true;
            continue;
        }
        return Ok((status, headers, json));
    }
}

#[cfg(test)]
pub(crate) mod test_util {
    use wiremock::Request;

    use crate::oauth::b64url_decode;

    pub fn dpop_claims(req: &Request) -> serde_json::Value {
        let proof = req.headers.get("dpop").unwrap().to_str().unwrap();
        let claims = proof.split('.').nth(1).unwrap();
        serde_json::from_slice(&b64url_decode(claims).unwrap()).unwrap()
    }

    /// Matches requests whose DPoP proof carries this nonce (or none, for `None`).
    pub struct DpopNonce(pub Option<&'static str>);

    impl wiremock::Match for DpopNonce {
        fn matches(&self, req: &Request) -> bool {
            req.headers.get("dpop").is_some() && dpop_claims(req).get("nonce").and_then(|n| n.as_str()) == self.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::*;
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn url(server: &MockServer, p: &str) -> Url {
        Url::parse(&format!("{}{p}", server.uri())).unwrap()
    }

    #[test]
    fn endpoint_policy_is_https_only() {
        assert!(check_endpoint("https://bsky.social", false).is_ok());
        for bad in [
            "http://bsky.social",
            "ftp://x",
            "https://u:p@x.example",
            "nope",
            "http://127.0.0.1:1",
        ] {
            assert!(check_endpoint(bad, false).is_err(), "{bad}");
        }
        assert!(check_endpoint("http://127.0.0.1:1/x", true).is_ok());
        assert!(check_endpoint("http://localhost:1/x", true).is_err());
    }

    #[tokio::test]
    async fn get_json_returns_status_and_body() {
        let server = MockServer::start().await;
        Mock::given(path("/ok"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"a":1})))
            .mount(&server)
            .await;
        let (status, body) = get_json(&client(), &url(&server, "/ok")).await.unwrap();
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["a"], 1);
    }

    #[tokio::test]
    async fn non_json_and_oversized_bodies_are_protocol_errors() {
        let server = MockServer::start().await;
        Mock::given(path("/html"))
            .respond_with(ResponseTemplate::new(200).set_body_string("<html>"))
            .mount(&server)
            .await;
        Mock::given(path("/big"))
            .respond_with(ResponseTemplate::new(200).set_body_string(format!("\"{}\"", "a".repeat(MAX_JSON_BYTES + 1))))
            .mount(&server)
            .await;
        assert!(matches!(
            get_json(&client(), &url(&server, "/html")).await,
            Err(HttpError::Protocol(_))
        ));
        assert!(matches!(
            get_json(&client(), &url(&server, "/big")).await,
            Err(HttpError::Protocol(_))
        ));
    }

    #[tokio::test]
    async fn empty_error_body_is_null_not_an_error() {
        let server = MockServer::start().await;
        Mock::given(path("/e"))
            .respond_with(ResponseTemplate::new(502))
            .mount(&server)
            .await;
        let (status, body) = get_json(&client(), &url(&server, "/e")).await.unwrap();
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert!(body.is_null());
    }

    #[tokio::test]
    async fn redirects_are_not_followed() {
        let server = MockServer::start().await;
        Mock::given(path("/r"))
            .respond_with(ResponseTemplate::new(302).insert_header("location", "https://evil.example/"))
            .mount(&server)
            .await;
        let (status, _) = get_json(&client(), &url(&server, "/r")).await.unwrap();
        assert_eq!(status, StatusCode::FOUND);
    }

    #[tokio::test]
    async fn unreachable_host_is_a_network_error() {
        let dead = Url::parse("http://127.0.0.1:9/").unwrap();
        assert!(matches!(get_json(&client(), &dead).await, Err(HttpError::Network(_))));
    }

    #[tokio::test]
    async fn dpop_send_retries_once_with_server_nonce() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/par"))
            .and(DpopNonce(None))
            .respond_with(
                ResponseTemplate::new(400)
                    .insert_header("dpop-nonce", "n-1")
                    .set_body_json(json!({"error":"use_dpop_nonce"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/par"))
            .and(DpopNonce(Some("n-1")))
            .and(header("content-type", "application/x-www-form-urlencoded"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({"request_uri":"urn:x"})))
            .expect(1)
            .mount(&server)
            .await;
        let (key, nonces) = (DpopKey::generate(), NonceStore::default());
        let body = Body::Form(vec![("a".into(), "b c".into())]);
        let (status, json) = dpop_send(
            &client(),
            &key,
            &nonces,
            Method::POST,
            &url(&server, "/par"),
            None,
            &body,
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(json["request_uri"], "urn:x");
        assert_eq!(nonces.get(&url(&server, "/")).as_deref(), Some("n-1"));
    }

    #[tokio::test]
    async fn dpop_send_gives_up_after_one_retry() {
        let server = MockServer::start().await;
        Mock::given(path("/x"))
            .respond_with(
                ResponseTemplate::new(401)
                    .insert_header("dpop-nonce", "again")
                    .insert_header("www-authenticate", r#"DPoP error="use_dpop_nonce""#),
            )
            .expect(2)
            .mount(&server)
            .await;
        let (key, nonces) = (DpopKey::generate(), NonceStore::default());
        let token = SecretString::new("tok");
        let (status, _) = dpop_send(
            &client(),
            &key,
            &nonces,
            Method::GET,
            &url(&server, "/x"),
            Some(&token),
            &Body::Empty,
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn dpop_send_binds_access_token() {
        let server = MockServer::start().await;
        Mock::given(path("/res"))
            .and(header("authorization", "DPoP tok-1"))
            .and(header("content-type", "application/json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .expect(1)
            .mount(&server)
            .await;
        let (key, nonces) = (DpopKey::generate(), NonceStore::default());
        let token = SecretString::new("tok-1");
        dpop_send(
            &client(),
            &key,
            &nonces,
            Method::POST,
            &url(&server, "/res"),
            Some(&token),
            &Body::Json(json!({"k":1})),
        )
        .await
        .unwrap();
        let reqs = server.received_requests().await.unwrap();
        let claims = dpop_claims(&reqs[0]);
        assert_eq!(claims["ath"], crate::oauth::dpop::access_token_hash("tok-1"));
        assert_eq!(claims["htm"], "POST");
    }
}
