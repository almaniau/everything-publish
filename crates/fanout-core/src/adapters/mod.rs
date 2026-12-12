//! Platform adapters: one module per platform, dispatched by `registry`.

pub mod bluesky;
pub mod instagram;
pub mod registry;
pub mod tiktok;
pub mod youtube;

/// Normalized publish failure (PLAN.md section 5.3). Decides retry behavior.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PublishError {
    #[error("The account needs to be reconnected.")]
    NeedsReauth,
    #[error("The platform is rate limiting uploads. Fanout will try again later.")]
    RateLimited { retry_after_secs: Option<u64> },
    #[error("Temporary problem: {0}")]
    Transient(String),
    #[error("{0}")]
    Validation(String),
    #[error("The platform could not process the video: {0}")]
    RemoteProcessingFailed(String),
    /// A daily or per-project quota is used up; the message says when it resets.
    #[error("{0}")]
    QuotaExhausted(String),
}

impl PublishError {
    /// Stable code stored in `publish_job.error_code`.
    pub fn code(&self) -> &'static str {
        match self {
            PublishError::NeedsReauth => "needs_reauth",
            PublishError::RateLimited { .. } => "rate_limited",
            PublishError::Transient(_) => "transient",
            PublishError::Validation(_) => "validation",
            PublishError::RemoteProcessingFailed(_) => "remote_processing_failed",
            PublishError::QuotaExhausted(_) => "quota_exhausted",
        }
    }
}

/// Processing phase of a job, persisted in `publish_job.phase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Transcoding,
    Uploading,
    RemoteProcessing,
    Publishing,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Transcoding => "transcoding",
            Phase::Uploading => "uploading",
            Phase::RemoteProcessing => "remote_processing",
            Phase::Publishing => "publishing",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_phases_are_stable() {
        assert_eq!(PublishError::NeedsReauth.code(), "needs_reauth");
        assert_eq!(
            PublishError::RateLimited { retry_after_secs: None }.code(),
            "rate_limited"
        );
        assert_eq!(PublishError::Transient("x".into()).code(), "transient");
        assert_eq!(PublishError::Validation("x".into()).code(), "validation");
        assert_eq!(
            PublishError::RemoteProcessingFailed("x".into()).code(),
            "remote_processing_failed"
        );
        assert_eq!(Phase::RemoteProcessing.as_str(), "remote_processing");
        assert_eq!(Phase::Transcoding.as_str(), "transcoding");
        assert_eq!(serde_json::to_string(&Phase::Uploading).unwrap(), "\"uploading\"");
    }
}
