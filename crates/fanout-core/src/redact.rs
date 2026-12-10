//! Scrubs credentials from any text before it reaches a log sink.
//!
//! Defense in depth: code should never log secrets in the first place, but every
//! log line still passes through [`redact`] so a mistake cannot leak a token.

use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

/// Replacement marker for removed values.
pub const REDACTED: &str = "[REDACTED]";

/// Return `input` with bearer tokens, OAuth parameters, credential headers, and
/// credential JSON fields replaced by [`REDACTED`]. Borrowed when nothing matched.
pub fn redact(input: &str) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(input);
    for (re, replacement) in RULES.iter() {
        if re.is_match(&out) {
            out = Cow::Owned(re.replace_all(&out, *replacement).into_owned());
        }
    }
    out
}

/// Ordered rules. Header lines first (whole value), then auth schemes, then
/// key=value parameters, then JSON string fields.
static RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    let rule = |pattern: &str, replacement: &'static str| {
        // Patterns are literals covered by tests; a failure here is a programming error.
        #[allow(clippy::expect_used)]
        (Regex::new(pattern).expect("valid redaction regex"), replacement)
    };
    vec![
        rule(
            r"(?im)\b((?:proxy-)?authorization|dpop|cookie|set-cookie|x-api-key)(\s*:\s*)[^\r\n]+",
            "${1}${2}[REDACTED]",
        ),
        rule(
            r"(?i)\b(bearer|dpop|basic)(\s+)[A-Za-z0-9\-._~+/]+=*",
            "${1}${2}[REDACTED]",
        ),
        rule(
            r"(?i)(^|[^A-Za-z0-9_])(access_token|refresh_token|id_token|code|code_verifier|client_secret|password|app_password|token|upload_id|upload_token)=([^&\s\x22']+)",
            "${1}${2}=[REDACTED]",
        ),
        rule(
            r#"(?i)"(access_token|refresh_token|id_token|code_verifier|client_secret|password|app_password|accessjwt|refreshjwt|authorization|dpop)"(\s*:\s*)"(?:[^"\\]|\\.)*""#,
            r#""${1}"${2}"[REDACTED]""#,
        ),
    ]
});

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const CANARY: &str = "c4n4ryS3cr3tV4lu3xyz";

    fn assert_scrubbed(line: &str) {
        let out = redact(line);
        assert!(!out.contains(CANARY), "leaked canary in: {out}");
        assert!(out.contains(REDACTED), "no marker in: {out}");
    }

    #[test]
    fn plain_text_is_borrowed_unchanged() {
        let line = "uploaded 42 bytes to youtube in 3s; error_code=400 status_code=201";
        assert!(matches!(redact(line), Cow::Borrowed(_)));
        assert_eq!(redact(line), line);
    }

    #[test]
    fn bearer_and_dpop_schemes() {
        assert_scrubbed(&format!("Authorization: Bearer {CANARY}"));
        assert_scrubbed(&format!("sending bearer {CANARY}.abc-def_ghi~jk+lm/no== now"));
        assert_scrubbed(&format!("Authorization: DPoP {CANARY}"));
        assert_scrubbed(&format!("Authorization: Basic {CANARY}"));
    }

    #[test]
    fn credential_headers_whole_value() {
        for h in [
            "authorization",
            "Proxy-Authorization",
            "DPoP",
            "Cookie",
            "set-cookie",
            "X-Api-Key",
        ] {
            assert_scrubbed(&format!("{h}: session={CANARY}; Path=/"));
        }
    }

    #[test]
    fn oauth_query_and_form_parameters() {
        for k in [
            "access_token",
            "refresh_token",
            "id_token",
            "code",
            "code_verifier",
            "client_secret",
            "password",
            "app_password",
            "token",
            "upload_id",
            "upload_token",
        ] {
            assert_scrubbed(&format!("GET http://127.0.0.1:53682/callback?state=s&{k}={CANARY}&x=1"));
            assert_scrubbed(&format!("grant_type=authorization_code&{k}={CANARY}"));
        }
    }

    #[test]
    fn parameter_names_are_matched_whole_word() {
        // error_code and status_code are diagnostics, not secrets.
        let line = "error_code=invalid_grant&status_code=401";
        assert_eq!(redact(line), line);
    }

    #[test]
    fn json_credential_fields() {
        for k in [
            "access_token",
            "refresh_token",
            "id_token",
            "code_verifier",
            "client_secret",
            "password",
            "app_password",
            "accessJwt",
            "refreshJwt",
            "authorization",
            "dpop",
        ] {
            assert_scrubbed(&format!(r#"{{"ok":true,"{k}" : "{CANARY}","n":1}}"#));
        }
    }

    #[test]
    fn json_error_codes_survive() {
        let line = r#"{"error":{"code":"invalid_request","message":"bad"}}"#;
        assert_eq!(redact(line), line);
    }

    #[test]
    fn surrounding_text_is_preserved() {
        let input = format!("before access_token={CANARY}&after=1 tail");
        let out = redact(&input);
        assert_eq!(out, format!("before access_token={REDACTED}&after=1 tail"));
    }

    proptest! {
        #[test]
        fn arbitrary_tokens_never_survive(secret in "[A-Za-z0-9._~+/-]{12,80}") {
            let templates = [
                format!("Authorization: Bearer {secret}"),
                format!("callback?code={secret}&state=abc"),
                format!(r#"{{"refresh_token":"{secret}"}}"#),
                format!("client_secret={secret}"),
                format!("Cookie: sid={secret}"),
            ];
            for t in templates {
                let out = redact(&t);
                prop_assert!(!out.contains(&secret), "leaked in {}", out);
            }
        }
    }
}
