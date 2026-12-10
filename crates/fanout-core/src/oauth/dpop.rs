//! DPoP (RFC 9449) with ES256 keys, as required by AT Protocol OAuth.
//!
//! One key per account; the private scalar is stored in the OS keychain (`SecretKey::DpopKey`).
//! Servers hand out nonces through the `DPoP-Nonce` header and demand them with
//! `use_dpop_nonce` errors; [`NonceStore`] remembers the latest nonce per origin.

use std::collections::HashMap;
use std::sync::Mutex;

use p256::ecdsa::SigningKey;
use reqwest::header::HeaderMap;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use url::Url;

use super::{b64url, random_bytes};
use crate::error::{CoreError, CoreResult};
use crate::secrets::SecretString;

pub struct DpopKey {
    #[allow(dead_code)]
    key: SigningKey,
}

impl std::fmt::Debug for DpopKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DpopKey([REDACTED])")
    }
}

impl DpopKey {
    pub fn generate() -> Self {
        todo!()
    }

    /// Restore from the keychain form (base64url of the 32-byte private scalar).
    pub fn from_secret(_secret: &SecretString) -> CoreResult<Self> {
        let _ = CoreError::Invalid(String::new());
        todo!()
    }

    pub fn to_secret(&self) -> SecretString {
        todo!()
    }

    /// Public JWK: `{"kty":"EC","crv":"P-256","x":..,"y":..}`.
    pub fn public_jwk(&self) -> Value {
        let _ = json!({});
        todo!()
    }

    /// RFC 7638 thumbprint (base64url SHA-256 of the canonical JWK members).
    pub fn thumbprint(&self) -> String {
        todo!()
    }

    /// A DPoP proof JWT for one request.
    pub fn proof(&self, _htm: &str, _url: &Url, _nonce: Option<&str>, _access_token: Option<&str>) -> String {
        let _ = (random_bytes::<16>, b64url);
        todo!()
    }
}

/// `htu`: the request URL without query or fragment.
pub fn htu(_url: &Url) -> String {
    todo!()
}

/// `ath`: base64url SHA-256 of the access token.
pub fn access_token_hash(_token: &str) -> String {
    let _ = Sha256::digest(b"");
    todo!()
}

/// True when the response asks the client to retry with a (new) nonce: an authorization
/// server's `400 {"error":"use_dpop_nonce"}` or a resource server's
/// `401` with `WWW-Authenticate: DPoP error="use_dpop_nonce"`.
pub fn needs_nonce_retry(_status: u16, _headers: &HeaderMap, _body: &[u8]) -> bool {
    todo!()
}

/// Latest server nonce per origin (scheme, host, port).
#[derive(Debug, Default)]
pub struct NonceStore {
    nonces: Mutex<HashMap<String, String>>,
}

impl NonceStore {
    pub fn get(&self, _url: &Url) -> Option<String> {
        let _ = &self.nonces;
        todo!()
    }

    /// Remember the `DPoP-Nonce` header if present.
    pub fn update(&self, _url: &Url, _headers: &HeaderMap) {
        todo!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oauth::b64url_decode;
    use p256::ecdsa::signature::Verifier;
    use p256::ecdsa::{Signature, VerifyingKey};
    use reqwest::header::{HeaderValue, WWW_AUTHENTICATE};

    fn decode_part(part: &str) -> Value {
        serde_json::from_slice(&b64url_decode(part).unwrap()).unwrap()
    }

    fn verifying_key_from_jwk(jwk: &Value) -> VerifyingKey {
        let x = b64url_decode(jwk["x"].as_str().unwrap()).unwrap();
        let y = b64url_decode(jwk["y"].as_str().unwrap()).unwrap();
        let mut sec1 = vec![4u8];
        sec1.extend_from_slice(&x);
        sec1.extend_from_slice(&y);
        VerifyingKey::from_sec1_bytes(&sec1).unwrap()
    }

    #[test]
    fn proof_has_dpop_header_claims_and_valid_es256_signature() {
        let key = DpopKey::generate();
        let url = Url::parse("https://pds.example/xrpc/com.atproto.repo.createRecord?x=1#frag").unwrap();
        let jwt = key.proof("POST", &url, Some("nonce-1"), Some("tok"));
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header = decode_part(parts[0]);
        assert_eq!(header["typ"], "dpop+jwt");
        assert_eq!(header["alg"], "ES256");
        assert_eq!(header["jwk"], key.public_jwk());
        assert!(header["jwk"].get("d").is_none(), "private key must not leak");
        let claims = decode_part(parts[1]);
        assert_eq!(claims["htm"], "POST");
        assert_eq!(claims["htu"], "https://pds.example/xrpc/com.atproto.repo.createRecord");
        assert_eq!(claims["nonce"], "nonce-1");
        assert_eq!(claims["ath"], access_token_hash("tok"));
        assert!(claims["jti"].as_str().unwrap().len() >= 16);
        let iat = claims["iat"].as_i64().unwrap();
        assert!((iat - time::OffsetDateTime::now_utc().unix_timestamp()).abs() < 5);

        let sig = Signature::from_slice(&b64url_decode(parts[2]).unwrap()).unwrap();
        let vk = verifying_key_from_jwk(&header["jwk"]);
        vk.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).unwrap();
    }

    #[test]
    fn proof_omits_optional_claims_and_jti_is_unique() {
        let key = DpopKey::generate();
        let url = Url::parse("https://as.example/oauth/par").unwrap();
        let a = key.proof("POST", &url, None, None);
        let b = key.proof("POST", &url, None, None);
        let ca = decode_part(a.split('.').nth(1).unwrap());
        let cb = decode_part(b.split('.').nth(1).unwrap());
        assert!(ca.get("nonce").is_none());
        assert!(ca.get("ath").is_none());
        assert_ne!(ca["jti"], cb["jti"]);
    }

    #[test]
    fn ath_is_base64url_sha256() {
        // sha256("") = e3b0c442...
        assert_eq!(access_token_hash(""), "47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU");
    }

    #[test]
    fn htu_strips_query_and_fragment() {
        let u = Url::parse("https://h.example:8443/a/b?q=1#f").unwrap();
        assert_eq!(htu(&u), "https://h.example:8443/a/b");
    }

    #[test]
    fn key_round_trips_through_secret_form() {
        let key = DpopKey::generate();
        let restored = DpopKey::from_secret(&key.to_secret()).unwrap();
        assert_eq!(key.public_jwk(), restored.public_jwk());
        assert_eq!(key.to_secret().expose().len(), 43);
        assert_ne!(key.public_jwk(), DpopKey::generate().public_jwk());
    }

    #[test]
    fn from_secret_rejects_garbage() {
        for bad in ["", "!!!", "AAAA", &"A".repeat(43)] {
            assert!(matches!(DpopKey::from_secret(&SecretString::new(bad)), Err(CoreError::Invalid(_))), "{bad}");
        }
    }

    #[test]
    fn thumbprint_follows_rfc7638_member_order() {
        let key = DpopKey::generate();
        let jwk = key.public_jwk();
        let canonical = format!(
            r#"{{"crv":"P-256","kty":"EC","x":"{}","y":"{}"}}"#,
            jwk["x"].as_str().unwrap(),
            jwk["y"].as_str().unwrap()
        );
        assert_eq!(key.thumbprint(), b64url(&Sha256::digest(canonical.as_bytes())));
    }

    #[test]
    fn debug_is_redacted() {
        let key = DpopKey::generate();
        assert_eq!(format!("{key:?}"), "DpopKey([REDACTED])");
    }

    #[test]
    fn detects_nonce_retry_signals() {
        let empty = HeaderMap::new();
        assert!(needs_nonce_retry(400, &empty, br#"{"error":"use_dpop_nonce","error_description":"x"}"#));
        assert!(!needs_nonce_retry(400, &empty, br#"{"error":"invalid_grant"}"#));
        assert!(!needs_nonce_retry(400, &empty, b"not json"));
        let mut www = HeaderMap::new();
        www.insert(WWW_AUTHENTICATE, HeaderValue::from_static(r#"DPoP error="use_dpop_nonce", error_description="fresh""#));
        assert!(needs_nonce_retry(401, &www, b""));
        let mut other = HeaderMap::new();
        other.insert(WWW_AUTHENTICATE, HeaderValue::from_static(r#"DPoP error="invalid_token""#));
        assert!(!needs_nonce_retry(401, &other, b""));
        assert!(!needs_nonce_retry(200, &www, b""));
    }

    #[test]
    fn nonce_store_is_per_origin() {
        let store = NonceStore::default();
        let a = Url::parse("https://as.example/oauth/token").unwrap();
        let a2 = Url::parse("https://as.example/oauth/par").unwrap();
        let b = Url::parse("https://pds.example/xrpc/x").unwrap();
        assert_eq!(store.get(&a), None);
        let mut h = HeaderMap::new();
        h.insert("dpop-nonce", HeaderValue::from_static("n1"));
        store.update(&a, &h);
        assert_eq!(store.get(&a2).as_deref(), Some("n1"));
        assert_eq!(store.get(&b), None);
        store.update(&a, &HeaderMap::new());
        assert_eq!(store.get(&a).as_deref(), Some("n1"), "absent header keeps the old nonce");
    }
}
