//! OAuth `state`: 32 random bytes per attempt, compared in constant time.

use subtle::ConstantTimeEq;

use super::{b64url, random_bytes};
use crate::secrets::SecretString;

#[derive(Debug)]
pub struct ExpectedState(SecretString);

impl ExpectedState {
    pub fn generate() -> Self {
        todo!()
    }

    pub fn value(&self) -> &str {
        self.0.expose()
    }

    /// Constant-time comparison (length is not secret).
    pub fn matches(&self, _candidate: &str) -> bool {
        todo!()
    }
}

#[allow(dead_code)]
fn ct_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

#[allow(dead_code)]
fn fresh() -> String {
    b64url(&random_bytes::<32>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_state_is_43_chars_and_unique() {
        let a = ExpectedState::generate();
        let b = ExpectedState::generate();
        assert_eq!(a.value().len(), 43);
        assert_ne!(a.value(), b.value());
    }

    #[test]
    fn matches_only_the_exact_value() {
        let s = ExpectedState::generate();
        let v = s.value().to_owned();
        assert!(s.matches(&v));
        assert!(!s.matches(&v[..42]));
        assert!(!s.matches(&format!("{v}x")));
        assert!(!s.matches(""));
        let mut flipped = v.clone().into_bytes();
        flipped[0] = if flipped[0] == b'A' { b'B' } else { b'A' };
        assert!(!s.matches(&String::from_utf8(flipped).unwrap()));
    }

    #[test]
    fn debug_is_redacted() {
        let s = ExpectedState::generate();
        assert!(!format!("{s:?}").contains(s.value()));
    }
}
