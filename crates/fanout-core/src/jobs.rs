//! Publish jobs: one per (video, account, batch), persisted with checkpoints and an event
//! timeline. The state machine is a pure function so it can be property-tested.

use std::str::FromStr;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::adapters::{Phase, PublishError};
use crate::db::{parse_col, Db};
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
        JobStatus::ALL
            .into_iter()
            .find(|j| j.as_str() == s)
            .ok_or_else(|| CoreError::Invalid(format!("unknown job status {s}")))
    }
}

/// Allowed transitions (PLAN.md section 5.6).
pub fn can_transition(from: JobStatus, to: JobStatus) -> bool {
    use JobStatus::*;
    matches!(
        (from, to),
        (Scheduled, Pending | Canceled)
            | (Pending, Processing | Canceled)
            | (
                Processing,
                Published | Limited | Failed | NeedsReauth | Pending | Canceled
            )
            | (Failed, Pending | Canceled)
            | (NeedsReauth, Pending | Canceled)
    )
}

/// Who can see a published video, on platforms that support it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Privacy {
    Public,
    Unlisted,
    Private,
}

impl Privacy {
    pub fn as_str(self) -> &'static str {
        match self {
            Privacy::Public => "public",
            Privacy::Unlisted => "unlisted",
            Privacy::Private => "private",
        }
    }
}

/// Per-job text and options resolved at compose time. Fields a platform does not use are
/// ignored by its adapter; new fields default so older rows still parse.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedMetadata {
    /// Post text (Bluesky), video description (YouTube), or caption (Instagram).
    pub text: String,
    pub alt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy: Option<Privacy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_for_kids: Option<bool>,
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

const SELECT: &str = "SELECT j.id, j.batch_id, j.video_id, j.account_id, j.platform, a.handle, v.title, j.status,
    j.phase, j.progress_pct, j.attempt, j.checkpoint_json, j.resolved_metadata_json, j.remote_id, j.remote_url,
    j.error_code, j.error_message, j.created_at, j.updated_at, j.published_at
    FROM publish_job j JOIN connected_account a ON a.id = j.account_id JOIN video v ON v.id = j.video_id";

fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Job> {
    let meta: String = r.get(12)?;
    Ok(Job {
        id: parse_col(r, 0)?,
        batch_id: parse_col(r, 1)?,
        video_id: parse_col(r, 2)?,
        account_id: parse_col(r, 3)?,
        platform: r.get(4)?,
        account_handle: r.get(5)?,
        video_title: r.get(6)?,
        status: parse_col(r, 7)?,
        phase: r.get(8)?,
        progress_pct: r.get::<_, Option<i64>>(9)?.and_then(|p| u8::try_from(p).ok()),
        attempt: u32::try_from(r.get::<_, i64>(10)?).unwrap_or(0),
        checkpoint_json: r.get(11)?,
        metadata: serde_json::from_str(&meta).unwrap_or_default(),
        remote_id: r.get(13)?,
        remote_url: r.get(14)?,
        error_code: r.get(15)?,
        error_message: r.get(16)?,
        created_at: r.get(17)?,
        updated_at: r.get(18)?,
        published_at: r.get(19)?,
    })
}

fn record_event(
    conn: &rusqlite::Connection,
    id: Uuid,
    from: Option<JobStatus>,
    to: JobStatus,
    phase: Option<&str>,
    detail: Option<&str>,
) -> CoreResult<()> {
    conn.execute(
        "INSERT INTO job_event (id, job_id, at, from_status, to_status, phase, detail) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![new_id().to_string(), id.to_string(), now_rfc3339(), from.map(JobStatus::as_str), to.as_str(), phase, detail],
    )?;
    Ok(())
}

fn status_of(db: &Db, id: Uuid) -> CoreResult<JobStatus> {
    let raw: Option<String> = db
        .conn()
        .query_row("SELECT status FROM publish_job WHERE id = ?1", [id.to_string()], |r| {
            r.get(0)
        })
        .optional()?;
    raw.ok_or_else(|| CoreError::NotFound(format!("job {id}")))?.parse()
}

/// Check the transition, run `update` (which sets `status = ?2`), and log the event.
fn transition(
    db: &Db,
    id: Uuid,
    to: JobStatus,
    update: &str,
    detail: Option<&str>,
    extra: &[&dyn rusqlite::ToSql],
) -> CoreResult<()> {
    let from = status_of(db, id)?;
    if !can_transition(from, to) {
        return Err(CoreError::Conflict(format!(
            "job cannot go from {} to {}",
            from.as_str(),
            to.as_str()
        )));
    }
    let (id_s, to_s) = (id.to_string(), to.as_str());
    let mut args: Vec<&dyn rusqlite::ToSql> = vec![&id_s, &to_s];
    args.extend_from_slice(extra);
    db.conn().execute(update, args.as_slice())?;
    record_event(db.conn(), id, Some(from), to, None, detail)
}

/// Create "publish now" jobs for one video, one per account, in a single batch.
pub fn create_now(db: &mut Db, video_id: Uuid, targets: &[(Uuid, ResolvedMetadata)]) -> CoreResult<Vec<Job>> {
    if targets.is_empty() {
        return Err(CoreError::Invalid("Choose at least one account.".into()));
    }
    let mut seen = std::collections::HashSet::new();
    if !targets.iter().all(|(a, _)| seen.insert(*a)) {
        return Err(CoreError::Invalid("Each account can be chosen once.".into()));
    }
    let batch = new_id();
    let now = now_rfc3339();
    let tx = db.conn_mut().transaction()?;
    let video_exists: Option<i64> = tx
        .query_row("SELECT 1 FROM video WHERE id = ?1", [video_id.to_string()], |r| {
            r.get(0)
        })
        .optional()?;
    if video_exists.is_none() {
        return Err(CoreError::NotFound(format!("video {video_id}")));
    }
    let mut ids = Vec::with_capacity(targets.len());
    for (account, meta) in targets {
        let row: Option<(String, String)> = tx
            .query_row(
                "SELECT platform, status FROM connected_account WHERE id = ?1",
                [account.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (platform, status) = row.ok_or_else(|| CoreError::NotFound(format!("account {account}")))?;
        if status == "disconnected" {
            return Err(CoreError::Invalid("That account is disconnected.".into()));
        }
        let id = new_id();
        let meta_json = serde_json::to_string(meta).map_err(|e| CoreError::Invalid(e.to_string()))?;
        tx.execute(
            "INSERT INTO publish_job (id, batch_id, video_id, account_id, platform, resolved_metadata_json, status,
             idempotency_key, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8, ?8)",
            params![
                id.to_string(),
                batch.to_string(),
                video_id.to_string(),
                account.to_string(),
                platform,
                meta_json,
                new_id().to_string(),
                now
            ],
        )?;
        record_event(&tx, id, None, JobStatus::Pending, None, None)?;
        ids.push(id);
    }
    tx.commit()?;
    ids.into_iter().map(|id| get(db, id)).collect()
}

pub fn get(db: &Db, id: Uuid) -> CoreResult<Job> {
    db.conn()
        .query_row(&format!("{SELECT} WHERE j.id = ?1"), [id.to_string()], from_row)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("job {id}")))
}

/// Newest first.
pub fn list(db: &Db) -> CoreResult<Vec<Job>> {
    let mut stmt = db
        .conn()
        .prepare(&format!("{SELECT} ORDER BY j.created_at DESC, j.id DESC"))?;
    let rows = stmt.query_map([], from_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Atomically move a pending job to processing. False if another worker got it first.
pub fn claim(db: &Db, id: Uuid) -> CoreResult<bool> {
    let now = now_rfc3339();
    let n = db.conn().execute(
        "UPDATE publish_job SET status = 'processing', attempt = attempt + 1, heartbeat_at = ?2, updated_at = ?2
         WHERE id = ?1 AND status = 'pending'",
        params![id.to_string(), now],
    )?;
    if n == 0 {
        status_of(db, id)?;
        return Ok(false);
    }
    record_event(
        db.conn(),
        id,
        Some(JobStatus::Pending),
        JobStatus::Processing,
        None,
        None,
    )?;
    Ok(true)
}

fn require_processing(db: &Db, id: Uuid, n: usize) -> CoreResult<()> {
    if n == 0 {
        let st = status_of(db, id)?;
        return Err(CoreError::Conflict(format!("job is {}, not processing", st.as_str())));
    }
    Ok(())
}

pub fn save_checkpoint(db: &Db, id: Uuid, phase: Phase, checkpoint_json: &str) -> CoreResult<()> {
    let n = db.conn().execute(
        "UPDATE publish_job SET phase = ?2, checkpoint_json = ?3, heartbeat_at = ?4, updated_at = ?4
         WHERE id = ?1 AND status = 'processing'",
        params![id.to_string(), phase.as_str(), checkpoint_json, now_rfc3339()],
    )?;
    require_processing(db, id, n)
}

pub fn set_progress(db: &Db, id: Uuid, pct: u8) -> CoreResult<()> {
    let n = db.conn().execute(
        "UPDATE publish_job SET progress_pct = ?2, heartbeat_at = ?3 WHERE id = ?1 AND status = 'processing'",
        params![id.to_string(), pct.min(100), now_rfc3339()],
    )?;
    require_processing(db, id, n)
}

pub fn mark_published(db: &Db, id: Uuid, remote_id: &str, remote_url: &str) -> CoreResult<()> {
    let now = now_rfc3339();
    transition(
        db,
        id,
        JobStatus::Published,
        "UPDATE publish_job SET status = ?2, remote_id = ?3, remote_url = ?4, published_at = ?5, updated_at = ?5,
         progress_pct = 100, error_code = NULL, error_message = NULL WHERE id = ?1",
        None,
        &[&remote_id, &remote_url, &now],
    )
}

/// The post went out, but the platform applied a restriction (for example YouTube kept it
/// private). `code` names the restriction; `message` tells the user what to do.
pub fn mark_limited(db: &Db, id: Uuid, remote_id: &str, remote_url: &str, code: &str, message: &str) -> CoreResult<()> {
    let now = now_rfc3339();
    transition(
        db,
        id,
        JobStatus::Limited,
        "UPDATE publish_job SET status = ?2, remote_id = ?3, remote_url = ?4, published_at = ?5, updated_at = ?5,
         progress_pct = 100, error_code = ?6, error_message = ?7 WHERE id = ?1",
        Some(code),
        &[&remote_id, &remote_url, &now, &code, &message],
    )
}

/// The user posted an Assisted Manual job themselves; `url` is their post (or profile) link.
pub fn mark_posted(db: &Db, id: Uuid, url: &str) -> CoreResult<()> {
    if !claim(db, id)? {
        return Err(CoreError::Conflict(
            "This post is not waiting for you to post it.".into(),
        ));
    }
    mark_limited(db, id, "manual", url, "manual", "You posted this yourself.")
}

/// Record a failure. `NeedsReauth` parks the job; everything else fails it (automatic
/// retries with backoff arrive in Phase 4).
pub fn mark_error(db: &Db, id: Uuid, err: &PublishError) -> CoreResult<JobStatus> {
    let to = if *err == PublishError::NeedsReauth {
        JobStatus::NeedsReauth
    } else {
        JobStatus::Failed
    };
    let (code, message, now) = (err.code(), err.to_string(), now_rfc3339());
    transition(
        db,
        id,
        to,
        "UPDATE publish_job SET status = ?2, error_code = ?3, error_message = ?4, updated_at = ?5 WHERE id = ?1",
        Some(code),
        &[&code, &message, &now],
    )?;
    Ok(to)
}

/// User-initiated retry of a failed or parked job. The checkpoint is kept so the job resumes.
pub fn retry(db: &Db, id: Uuid) -> CoreResult<()> {
    if !matches!(status_of(db, id)?, JobStatus::Failed | JobStatus::NeedsReauth) {
        return Err(CoreError::Conflict("Only failed jobs can be retried.".into()));
    }
    let now = now_rfc3339();
    transition(
        db,
        id,
        JobStatus::Pending,
        "UPDATE publish_job SET status = ?2, error_code = NULL, error_message = NULL, updated_at = ?3 WHERE id = ?1",
        Some("retry"),
        &[&now],
    )
}

/// On launch: jobs left in `processing` resume from their checkpoint.
pub fn recover_interrupted(db: &Db) -> CoreResult<Vec<Uuid>> {
    let mut stmt = db
        .conn()
        .prepare("SELECT id FROM publish_job WHERE status = 'processing' ORDER BY created_at")?;
    let ids: Vec<Uuid> = stmt.query_map([], |r| parse_col(r, 0))?.collect::<Result<_, _>>()?;
    let now = now_rfc3339();
    for id in &ids {
        transition(
            db,
            *id,
            JobStatus::Pending,
            "UPDATE publish_job SET status = ?2, updated_at = ?3 WHERE id = ?1",
            Some("resumed after restart"),
            &[&now],
        )?;
    }
    Ok(ids)
}

/// One timeline entry: (to_status, phase, detail).
pub type JobEvent = (String, Option<String>, Option<String>);

/// Event timeline for one job, oldest first.
pub fn events(db: &Db, id: Uuid) -> CoreResult<Vec<JobEvent>> {
    let mut stmt = db
        .conn()
        .prepare("SELECT to_status, phase, detail FROM job_event WHERE job_id = ?1 ORDER BY at, rowid")?;
    let rows = stmt.query_map([id.to_string()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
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
            video: Some(VideoStream {
                codec: "h264".into(),
                width: 10,
                height: 10,
                rotation: 0,
                fps: None,
            }),
            audio: None,
        };
        let video = crate::videos::insert(&db, std::path::Path::new("/v/clip.mp4"), &media)
            .unwrap()
            .id;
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
                let tokens = AccountTokens {
                    access: SecretString::new("t"),
                    refresh: None,
                    dpop_key: None,
                    app_password: None,
                };
                accounts::upsert_connected(&mut db, &secrets, new, &tokens).unwrap().id
            })
            .collect();
        Fixture { db, video, accounts }
    }

    fn meta(text: &str) -> ResolvedMetadata {
        ResolvedMetadata {
            text: text.into(),
            alt: None,
            ..Default::default()
        }
    }

    fn one_job(f: &mut Fixture) -> Job {
        create_now(&mut f.db, f.video, &[(f.accounts[0], meta("hi"))])
            .unwrap()
            .remove(0)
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
                assert_eq!(
                    can_transition(from, to),
                    allowed.contains(&(from, to)),
                    "{from:?} -> {to:?}"
                );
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
        let targets = [
            (f.accounts[0], meta("one")),
            (
                f.accounts[1],
                ResolvedMetadata {
                    text: "two".into(),
                    alt: Some("alt".into()),
                    ..Default::default()
                },
            ),
        ];
        let jobs = create_now(&mut f.db, f.video, &targets).unwrap();
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].batch_id, jobs[1].batch_id);
        assert!(jobs
            .iter()
            .all(|j| j.status == JobStatus::Pending && j.platform == "bluesky" && j.video_title == "clip"));
        assert_eq!(jobs[1].metadata.alt.as_deref(), Some("alt"));
        assert_eq!(jobs[0].account_handle, "a0.test");
        assert_eq!(
            events(&f.db, jobs[0].id).unwrap(),
            vec![("pending".to_string(), None, None)]
        );
        assert_eq!(list(&f.db).unwrap().len(), 2);
    }

    #[test]
    fn create_now_validates_inputs() {
        let mut f = fixture(1);
        assert!(matches!(
            create_now(&mut f.db, f.video, &[]),
            Err(CoreError::Invalid(_))
        ));
        let dup = [(f.accounts[0], meta("a")), (f.accounts[0], meta("b"))];
        assert!(matches!(
            create_now(&mut f.db, f.video, &dup),
            Err(CoreError::Invalid(_))
        ));
        assert!(matches!(
            create_now(&mut f.db, new_id(), &[(f.accounts[0], meta("a"))]),
            Err(CoreError::NotFound(_))
        ));
        assert!(matches!(
            create_now(&mut f.db, f.video, &[(new_id(), meta("a"))]),
            Err(CoreError::NotFound(_))
        ));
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
        assert_eq!(
            (j.phase.as_deref(), j.progress_pct, j.checkpoint_json.as_str()),
            (Some("uploading"), Some(100), r#"{"rkey":"k"}"#)
        );
        mark_published(&f.db, job.id, "at://u", "https://bsky.app/x").unwrap();
        let j = get(&f.db, job.id).unwrap();
        assert_eq!(j.status, JobStatus::Published);
        assert_eq!(j.remote_url.as_deref(), Some("https://bsky.app/x"));
        assert!(j.published_at.is_some());
        let statuses: Vec<String> = events(&f.db, job.id).unwrap().into_iter().map(|e| e.0).collect();
        assert_eq!(statuses, ["pending", "processing", "published"]);
    }

    #[test]
    fn limited_jobs_keep_their_link_and_explain_the_restriction() {
        let mut f = fixture(1);
        let job = one_job(&mut f);
        claim(&f.db, job.id).unwrap();
        mark_limited(
            &f.db,
            job.id,
            "vid1",
            "https://www.youtube.com/shorts/vid1",
            "private_only",
            "Kept private.",
        )
        .unwrap();
        let j = get(&f.db, job.id).unwrap();
        assert_eq!(j.status, JobStatus::Limited);
        assert!(j.status.is_terminal());
        assert_eq!(j.remote_url.as_deref(), Some("https://www.youtube.com/shorts/vid1"));
        assert_eq!(j.error_code.as_deref(), Some("private_only"));
        assert_eq!(j.error_message.as_deref(), Some("Kept private."));
        assert_eq!(j.progress_pct, Some(100));
        assert!(j.published_at.is_some());
    }

    #[test]
    fn a_post_the_user_made_is_recorded_once_as_manual() {
        let mut f = fixture(1);
        let job = one_job(&mut f);
        mark_posted(&f.db, job.id, "https://www.instagram.com/reel/A/").unwrap();
        let j = get(&f.db, job.id).unwrap();
        assert_eq!(j.status, JobStatus::Limited);
        assert_eq!(j.error_code.as_deref(), Some("manual"));
        assert_eq!(j.remote_url.as_deref(), Some("https://www.instagram.com/reel/A/"));
        assert!(j.error_message.unwrap().contains("posted"));
        assert!(matches!(
            mark_posted(&f.db, job.id, "https://www.instagram.com/reel/A/"),
            Err(CoreError::Conflict(_))
        ));
    }

    #[test]
    fn illegal_transitions_are_rejected() {
        let mut f = fixture(1);
        let job = one_job(&mut f);
        assert!(
            matches!(mark_published(&f.db, job.id, "u", "x"), Err(CoreError::Conflict(_))),
            "pending cannot publish"
        );
        assert!(matches!(retry(&f.db, job.id), Err(CoreError::Conflict(_))));
        assert!(matches!(get(&f.db, new_id()), Err(CoreError::NotFound(_))));
    }

    #[test]
    fn errors_park_or_fail_and_retry_clears_them() {
        let mut f = fixture(1);
        let job = one_job(&mut f);
        claim(&f.db, job.id).unwrap();
        assert_eq!(
            mark_error(&f.db, job.id, &PublishError::NeedsReauth).unwrap(),
            JobStatus::NeedsReauth
        );
        retry(&f.db, job.id).unwrap();
        let j = get(&f.db, job.id).unwrap();
        assert_eq!((j.status, j.error_code.as_deref()), (JobStatus::Pending, None));
        claim(&f.db, job.id).unwrap();
        let st = mark_error(&f.db, job.id, &PublishError::Validation("too long".into())).unwrap();
        assert_eq!(st, JobStatus::Failed);
        let j = get(&f.db, job.id).unwrap();
        assert_eq!(
            (j.error_code.as_deref(), j.error_message.as_deref()),
            (Some("validation"), Some("too long"))
        );
    }

    #[test]
    fn interrupted_jobs_resume_as_pending() {
        let mut f = fixture(2);
        let jobs = create_now(
            &mut f.db,
            f.video,
            &[(f.accounts[0], meta("a")), (f.accounts[1], meta("b"))],
        )
        .unwrap();
        claim(&f.db, jobs[0].id).unwrap();
        assert_eq!(recover_interrupted(&f.db).unwrap(), vec![jobs[0].id]);
        assert_eq!(get(&f.db, jobs[0].id).unwrap().status, JobStatus::Pending);
        assert!(recover_interrupted(&f.db).unwrap().is_empty());
    }
}
