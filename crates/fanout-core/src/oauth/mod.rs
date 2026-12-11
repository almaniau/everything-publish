//! OAuth building blocks shared by every platform adapter: PKCE, state, the loopback
//! redirect listener, browser hand-off, and DPoP (AT Protocol).

pub mod atproto;
pub mod browser;
pub mod dpop;
pub mod http;
pub mod loopback;
pub mod oauth2;
pub mod pkce;
pub mod state;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;

/// Cryptographically secure random bytes from the OS. Panics only if the OS RNG is unavailable,
/// which is unrecoverable for an app whose security depends on it.
pub(crate) fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    #[allow(clippy::expect_used)]
    getrandom::fill(&mut buf).expect("OS random number generator unavailable");
    buf
}

pub(crate) fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s).ok()
}
