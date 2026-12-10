//! Publish jobs: one per (video, account, batch), persisted with checkpoints and an event
//! timeline. The state machine is a pure function so it can be property-tested.

use std::str::FromStr;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::adapters::{Phase, PublishError};
use crate::db::{parse_col, parse_opt_col, Db};
use crate::error::{CoreError, CoreResult};
use crate::ids::{new_id, now_rfc3339};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Scheduled,
    Pending,
    Processing,
    Published,
    Limited,
    Failed,
    NeedsReauth,
    Canceled,
}

impl JobStatus {
    pub const ALL: [JobStatus; 8] = [
        JobStatus::Scheduled,
        JobStatus::Pending,
        JobStatus::Processing,
        JobStatus::Published,
        JobStatus::Limited,
        JobStatus::Failed,
        JobStatus::NeedsReauth,
        JobStatus::Canceled,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            JobStatus::Scheduled => "scheduled",
            JobStatus::Pending => "pending",
            JobStatus::Processing => "processing",
            JobStatus::Published => "published",
            JobStatus::Limited => "limited",
            JobStatus::Failed => "failed",
            JobStatus::NeedsReauth => "needs_reauth",
            JobStatus::Canceled => "canceled",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, JobStatus::Published | JobStatus::Limited | JobStatus::Canceled)
    }
}

impl FromStr for JobStatus {
    type Err = CoreError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        JobStatus::ALL.into_iter().find(|j| j.as_str() == s).ok_or_else(|| CoreError::Invalid(format!("unknown job status {s}")))
    }
}

/// Allowed transitions (PLAN.md section 5.6).
pub fn can_transition(_from: JobStatus, _to: JobStatus) -> bool {
    todo!()
}

/// Per-job text resolved at compose time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedMetadata {
    pub text: String,
    pub alt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Job {
    pub id: Uuid,
    pub batch_id: Uuid,
    pub video_id: Uuid,
    pub account_id: Uuid,
    pub platform: String,
    pub account_handle: String,
    pub video_title: String,
    pub status: JobStatus,
    pub phase: Option<String>,
    pub progress_pct: Option<u8>,
    pub attempt: u32,
    #[serde(skip)]
    pub checkpoint_json: String,
    #[serde(skip)]
    pub metadata: ResolvedMetadata,
    pub remote_id: Option<String>,
    pub remote_url: Option<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub published_at: Option<String>,
}

/// Create "publish now" jobs for one video, one per account, in a single batch.
pub fn create_now(_db: &mut Db, _video_id: Uuid, _targets: &[(Uuid, ResolvedMetadata)]) -> CoreResult<Vec<Job>> {
    let _ = (params![], new_id, now_rfc3339, parse_col::<Uuid>, parse_opt_col::<Uuid>);
    todo!()
}

pub fn get(_db: &Db, _id: Uuid) -> CoreResult<Job> {
    todo!()
}

/// Newest first.
pub fn list(_db: &Db) -> CoreResult<Vec<Job>> {
    todo!()
}

/// Atomically move a pending job to processing. False if another worker got it first.
pub fn claim(_db: &Db, _id: Uuid) -> CoreResult<bool> {
    todo!()
}

pub fn save_checkpoint(_db: &Db, _id: Uuid, _phase: Phase, _checkpoint_json: &str) -> CoreResult<()> {
    todo!()
}

pub fn set_progress(_db: &Db, _id: Uuid, _pct: u8) -> CoreResult<()> {
    todo!()
}

pub fn mark_published(_db: &Db, _id: Uuid, _remote_id: &str, _remote_url: &str) -> CoreResult<()> {
    todo!()
}

/// Record a failure. `NeedsReauth` parks the job; everything else fails it (automatic
/// retries with backoff arrive in Phase 4).
pub fn mark_error(_db: &Db, _id: Uuid, _err: &PublishError) -> CoreResult<JobStatus> {
    todo!()
}

/// User-initiated retry of a failed or parked job.
pub fn retry(_db: &Db, _id: Uuid) -> CoreResult<()> {
    todo!()
}

/// On launch: jobs left in `processing` resume from their checkpoint.
pub fn recover_interrupted(_db: &Db) -> CoreResult<Vec<Uuid>> {
    todo!()
}

/// Event timeline for one job, oldest first: (to_status, phase, detail).
pub fn events(_db: &Db, _id: Uuid) -> CoreResult<Vec<(String, Option<String>, Option<String>)>> {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{self, AccountTokens, NewAccount};
    use crate::media::probe::{MediaInfo, VideoStream};
    use crate::platform::PlatformId;
    use crate::secrets::{MemorySecretStore, SecretString};
    use proptest::prelude::*;

    struct Fixture {
        db: Db,
        video: Uuid,
        accounts: Vec<Uuid>,
    }

    fn fixture(n_accounts: usize) -> Fixture {
        let mut db = Db::open_in_memory().unwrap();
        let secrets = MemorySecretStore::new();
        let media = MediaInfo {
            size_bytes: 10,
            duration_ms: Some(1000),
            container: "mp4".into(),
            video: Some(VideoStream { codec: "h264".into(), width: 10, height: 10, rotation: 0, fps: None }),
            audio: None,
        };
        let video = crate::videos::insert(&db, std::path::Path::new("/v/clip.mp4"), &media).unwrap().id;
        let accounts = (0..n_accounts)
            .map(|i| {
                let new = NewAccount {
                    platform: PlatformId::Bluesky,
                    credential_id: None,
                    remote_account_id: format!("did:plc:a{i}"),
                    handle: format!("a{i}.test"),
                    display_name: None,
                    server_url: None,
                    scopes_granted: vec![],
                    access_expires_at: None,
                    refresh_expires_at: None,
                };
                let tokens = AccountTokens { access: SecretString::new("t"), refresh: None, dpop_key: None, app_password: None };
                accounts::upsert_connected(&mut db, &secrets, new, &tokens).unwrap().id
            })
            .collect();
        Fixture { db, video, accounts }
    }

    fn meta(text: &str) -> ResolvedMetadata {
        ResolvedMetadata { text: text.into(), alt: None }
    }

    fn one_job(f: &mut Fixture) -> Job {
        create_now(&mut f.db, f.video, &[(f.accounts[0], meta("hi"))]).unwrap().remove(0)
    }

    #[test]
    fn transition_table() {
        use JobStatus::*;
        let allowed = [
            (Scheduled, Pending),
            (Scheduled, Canceled),
            (Pending, Processing),
            (Pending, Canceled),
            (Processing, Published),
            (Processing, Limited),
            (Processing, Failed),
            (Processing, NeedsReauth),
            (Processing, Pending),
            (Processing, Canceled),
            (Failed, Pending),
            (NeedsReauth, Pending),
            (NeedsReauth, Canceled),
            (Failed, Canceled),
        ];
        for from in JobStatus::ALL {
            for to in JobStatus::ALL {
                assert_eq!(can_transition(from, to), allowed.contains(&(from, to)), "{from:?} -> {to:?}");
            }
        }
    }

    proptest! {
        #[test]
        fn terminal_states_never_change(from in 0usize..8, to in 0usize..8) {
            let (from, to) = (JobStatus::ALL[from], JobStatus::ALL[to]);
            if from.is_terminal() {
                prop_assert!(!can_transition(from, to));
            }
        }
    }

    #[test]
    fn status_round_trips_through_strings() {
        for s in JobStatus::ALL {
            assert_eq!(s.as_str().parse::<JobStatus>().unwrap(), s);
        }
        assert!("nope".parse::<JobStatus>().is_err());
    }

    #[test]
    fn create_now_makes_one_pending_job_per_account_in_one_batch() {
        let mut f = fixture(2);
        let targets = [(f.accounts[0], meta("one")), (f.accounts[1], ResolvedMetadata { text: "two".into(), alt: Some("alt".into()) })];
        let jobs = create_now(&mut f.db, f.video, &targets).unwrap();
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].batch_id, jobs[1].batch_id);
        assert!(jobs.iter().all(|j| j.status == JobStatus::Pending && j.platform == "bluesky" && j.video_title == "clip"));
        assert_eq!(jobs[1].metadata.alt.as_deref(), Some("alt"));
        assert_eq!(jobs[0].account_handle, "a0.test");
        assert_eq!(events(&f.db, jobs[0].id).unwrap(), vec![("pending".to_string(), None, None)]);
        assert_eq!(list(&f.db).unwrap().len(), 2);
    }

    #[test]
    fn create_now_validates_inputs() {
        let mut f = fixture(1);
        assert!(matches!(create_now(&mut f.db, f.video, &[]), Err(CoreError::Invalid(_))));
        let dup = [(f.accounts[0], meta("a")), (f.accounts[0], meta("b"))];
        assert!(matches!(create_now(&mut f.db, f.video, &dup), Err(CoreError::Invalid(_))));
        assert!(matches!(create_now(&mut f.db, new_id(), &[(f.accounts[0], meta("a"))]), Err(CoreError::NotFound(_))));
        assert!(matches!(create_now(&mut f.db, f.video, &[(new_id(), meta("a"))]), Err(CoreError::NotFound(_))));
        assert!(list(&f.db).unwrap().is_empty(), "nothing persisted on error");
    }

    #[test]
    fn claim_is_exclusive() {
        let mut f = fixture(1);
        let job = one_job(&mut f);
        assert!(claim(&f.db, job.id).unwrap());
        assert!(!claim(&f.db, job.id).unwrap());
        let j = get(&f.db, job.id).unwrap();
        assert_eq!((j.status, j.attempt), (JobStatus::Processing, 1));
    }

    #[test]
    fn checkpoint_progress_and_publish() {
        let mut f = fixture(1);
        let job = one_job(&mut f);
        claim(&f.db, job.id).unwrap();
        save_checkpoint(&f.db, job.id, Phase::Uploading, r#"{"rkey":"k"}"#).unwrap();
        set_progress(&f.db, job.id, 150).unwrap();
        let j = get(&f.db, job.id).unwrap();
        assert_eq!((j.phase.as_deref(), j.progress_pct, j.checkpoint_json.as_str()), (Some("uploading"), Some(100), r#"{"rkey":"k"}"#));
        mark_published(&f.db, job.id, "at://u", "https://bsky.app/x").unwrap();
        let j = get(&f.db, job.id).unwrap();
        assert_eq!(j.status, JobStatus::Published);
        assert_eq!(j.remote_url.as_deref(), Some("https://bsky.app/x"));
        assert!(j.published_at.is_some());
        let statuses: Vec<String> = events(&f.db, job.id).unwrap().into_iter().map(|e| e.0).collect();
        assert_eq!(statuses, ["pending", "processing", "published"]);
    }

    #[test]
    fn illegal_transitions_are_rejected() {
        let mut f = fixture(1);
        let job = one_job(&mut f);
        assert!(matches!(mark_published(&f.db, job.id, "u", "x"), Err(CoreError::Conflict(_))), "pending cannot publish");
        assert!(matches!(retry(&f.db, job.id), Err(CoreError::Conflict(_))));
        assert!(matches!(get(&f.db, new_id()), Err(CoreError::NotFound(_))));
    }

    #[test]
    fn errors_park_or_fail_and_retry_clears_them() {
        let mut f = fixture(1);
        let job = one_job(&mut f);
        claim(&f.db, job.id).unwrap();
        assert_eq!(mark_error(&f.db, job.id, &PublishError::NeedsReauth).unwrap(), JobStatus::NeedsReauth);
        retry(&f.db, job.id).unwrap();
        let j = get(&f.db, job.id).unwrap();
        assert_eq!((j.status, j.error_code.as_deref()), (JobStatus::Pending, None));
        claim(&f.db, job.id).unwrap();
        let st = mark_error(&f.db, job.id, &PublishError::Validation("too long".into())).unwrap();
        assert_eq!(st, JobStatus::Failed);
        let j = get(&f.db, job.id).unwrap();
        assert_eq!((j.error_code.as_deref(), j.error_message.as_deref()), (Some("validation"), Some("too long")));
    }

    #[test]
    fn interrupted_jobs_resume_as_pending() {
        let mut f = fixture(2);
        let jobs = create_now(&mut f.db, f.video, &[(f.accounts[0], meta("a")), (f.accounts[1], meta("b"))]).unwrap();
        claim(&f.db, jobs[0].id).unwrap();
        assert_eq!(recover_interrupted(&f.db).unwrap(), vec![jobs[0].id]);
        assert_eq!(get(&f.db, jobs[0].id).unwrap().status, JobStatus::Pending);
        assert!(recover_interrupted(&f.db).unwrap().is_empty());
    }
}
