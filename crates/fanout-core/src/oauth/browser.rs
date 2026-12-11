//! Hand-off to the system browser (RFC 8252: no embedded web views). The opener itself lives
//! in the app shell; the core only decides which URLs may be opened.

use url::Url;

use crate::error::{CoreError, CoreResult};

pub trait Browser: Send + Sync {
    fn open(&self, url: &Url) -> Result<(), String>;
}

/// Only `https://` URLs without embedded credentials may be opened. `allow_insecure` permits
/// `http://127.0.0.1` for tests against local mock servers and is never set in the app.
pub fn check_authorization_url(raw: &str, allow_insecure: bool) -> CoreResult<Url> {
    let invalid = || CoreError::Invalid("The sign-in address is not a secure https:// URL.".into());
    let url = Url::parse(raw).map_err(|_| invalid())?;
    if !url.username().is_empty() || url.password().is_some() || url.host_str().is_none() {
        return Err(invalid());
    }
    match url.scheme() {
        "https" => Ok(url),
        "http" if allow_insecure && url.host_str() == Some("127.0.0.1") => Ok(url),
        _ => Err(invalid()),
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;
    use std::sync::Mutex;

    /// Records opened URLs instead of launching a browser.
    #[derive(Default)]
    pub struct RecordingBrowser {
        pub opened: Mutex<Vec<Url>>,
        pub fail: bool,
    }

    /// Plays the user's browser for OAuth2 flows: answers the loopback redirect from the
    /// authorization URL with `code` and the URL's own `state`.
    pub struct CallbackBrowser {
        pub code: String,
        pub opened: Mutex<Vec<Url>>,
    }

    impl CallbackBrowser {
        pub fn new(code: &str) -> Self {
            Self {
                code: code.to_owned(),
                opened: Mutex::new(Vec::new()),
            }
        }
    }

    #[allow(clippy::unwrap_used)]
    impl Browser for CallbackBrowser {
        fn open(&self, url: &Url) -> Result<(), String> {
            use std::io::{Read, Write};
            self.opened.lock().unwrap().push(url.clone());
            let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
            let redirect = Url::parse(&q["redirect_uri"]).unwrap();
            let (port, host) = (redirect.port().unwrap(), redirect.host_str().unwrap().to_owned());
            let target = format!("/callback?code={}&state={}", self.code, q["state"]);
            std::thread::spawn(move || {
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(s, "GET {target} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n").unwrap();
                let mut out = String::new();
                let _ = s.read_to_string(&mut out);
            });
            Ok(())
        }
    }

    impl Browser for RecordingBrowser {
        fn open(&self, url: &Url) -> Result<(), String> {
            if self.fail {
                return Err("no browser".into());
            }
            #[allow(clippy::unwrap_used)]
            self.opened.lock().unwrap().push(url.clone());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_https() {
        let u = check_authorization_url("https://bsky.social/oauth/authorize?request_uri=x", false).unwrap();
        assert_eq!(u.host_str(), Some("bsky.social"));
    }

    #[test]
    fn rejects_non_https_schemes_and_credentials() {
        for bad in [
            "http://bsky.social/oauth/authorize",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://user:pass@bsky.social/x",
            "not a url",
        ] {
            assert!(
                matches!(check_authorization_url(bad, false), Err(CoreError::Invalid(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn insecure_mode_allows_only_loopback_http() {
        assert!(check_authorization_url("http://127.0.0.1:9999/authorize", true).is_ok());
        assert!(check_authorization_url("http://example.com/authorize", true).is_err());
    }

    #[test]
    fn recording_browser_records_and_can_fail() {
        let b = testing::RecordingBrowser::default();
        let u = Url::parse("https://a.example/").unwrap();
        b.open(&u).unwrap();
        assert_eq!(b.opened.lock().unwrap().len(), 1);
        let f = testing::RecordingBrowser {
            fail: true,
            ..Default::default()
        };
        assert!(f.open(&u).is_err());
    }
}
