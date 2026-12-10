//! PKCE (RFC 7636), S256 only. TikTok expects the challenge hex-encoded instead of base64url.

use sha2::{Digest, Sha256};

use super::{b64url, random_bytes};
use crate::secrets::SecretString;

pub const METHOD: &str = "S256";

/// A fresh verifier and its challenge. Create one per authorization attempt.
#[derive(Debug)]
pub struct Pkce {
    verifier: SecretString,
    challenge: String,
}

impl Pkce {
    /// Standard S256: challenge = base64url(sha256(verifier)).
    pub fn generate() -> Self {
        let verifier = new_verifier();
        let challenge = s256_challenge(&verifier);
        Self {
            verifier: SecretString::new(verifier),
            challenge,
        }
    }

    /// TikTok variant: challenge = hex(sha256(verifier)).
    pub fn generate_hex() -> Self {
        let verifier = new_verifier();
        let challenge = s256_challenge_hex(&verifier);
        Self {
            verifier: SecretString::new(verifier),
            challenge,
        }
    }

    pub fn verifier(&self) -> &SecretString {
        &self.verifier
    }

    pub fn challenge(&self) -> &str {
        &self.challenge
    }
}

pub fn s256_challenge(verifier: &str) -> String {
    b64url(&sha256(verifier))
}

pub fn s256_challenge_hex(verifier: &str) -> String {
    sha256(verifier).iter().map(|b| format!("{b:02x}")).collect()
}

/// 32 random bytes, base64url: 43 unreserved characters (RFC 7636 section 4.1).
fn new_verifier() -> String {
    b64url(&random_bytes::<32>())
}

fn sha256(input: &str) -> Vec<u8> {
    Sha256::digest(input.as_bytes()).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oauth::b64url_decode;

    // RFC 7636 appendix B.
    const RFC_VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const RFC_CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    fn is_unreserved(c: char) -> bool {
        c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~')
    }

    #[test]
    fn s256_matches_rfc7636_appendix_b() {
        assert_eq!(s256_challenge(RFC_VERIFIER), RFC_CHALLENGE);
    }

    #[test]
    fn hex_variant_encodes_the_same_digest() {
        let digest = b64url_decode(RFC_CHALLENGE).unwrap();
        let expected: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(s256_challenge_hex(RFC_VERIFIER), expected);
        assert_eq!(expected.len(), 64);
    }

    #[test]
    fn generated_verifier_is_43_unreserved_chars_and_challenge_matches() {
        let p = Pkce::generate();
        let v = p.verifier().expose();
        assert_eq!(v.len(), 43);
        assert!(v.chars().all(is_unreserved));
        assert_eq!(p.challenge(), s256_challenge(v));
    }

    #[test]
    fn hex_generation_uses_hex_challenge() {
        let p = Pkce::generate_hex();
        assert_eq!(p.challenge(), s256_challenge_hex(p.verifier().expose()));
    }

    #[test]
    fn each_attempt_gets_a_fresh_verifier() {
        assert_ne!(
            Pkce::generate().verifier().expose(),
            Pkce::generate().verifier().expose()
        );
    }

    #[test]
    fn debug_does_not_print_the_verifier() {
        let p = Pkce::generate();
        assert!(!format!("{p:?}").contains(p.verifier().expose()));
    }
}
