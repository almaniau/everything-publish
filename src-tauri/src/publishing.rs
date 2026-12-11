//! Phase 2 command logic: accounts (Bluesky connect), videos, and publish jobs.
//! Plain functions over [`AppState`]; `commands.rs` adds the window glue and task spawning.

use fanout_core::accounts::{self, ConnectedAccount};
use fanout_core::adapters::bluesky::{auth as bsky_auth, post};
use fanout_core::jobs::{self, Job, JobStatus, ResolvedMetadata};
use fanout_core::media::locate::{locate, Search, Tool};
use fanout_core::media::probe;
use fanout_core::oauth::atproto::AuthError;
use fanout_core::oauth::browser::Browser;
use fanout_core::oauth::loopback::{CancellationToken, LoopbackError};
use fanout_core::platform::PlatformId;
use fanout_core::runner::RunnerCtx;
use fanout_core::settings;
use fanout_core::videos::{self, Video};
use serde::Deserialize;
use url::Url;
use uuid::Uuid;

use crate::api::{db, secrets, ApiError, ApiResult, ErrorCode};
use crate::state::AppState;

impl From<AuthError> for ApiError {
    fn from(e: AuthError) -> Self {
        match e {
            AuthError::Invalid(m) => Self::new(ErrorCode::Invalid, m),
            AuthError::Network(host) => Self::new(
                ErrorCode::Network,
                format!("Could not reach {host}. Check your internet connection and try again."),
            ),
            AuthError::Protocol(detail) => {
                tracing::warn!(%detail, "sign-in server answered unexpectedly");
                Self::new(
                    ErrorCode::Remote,
                    "The sign-in server answered unexpectedly. Try again later.",
                )
            }
            e @ AuthError::InvalidGrant => Self::new(ErrorCode::Invalid, capitalize(&e.to_string())),
            AuthError::Loopback(l) => {
                let code = match l {
                    LoopbackError::Canceled => ErrorCode::Canceled,
                    LoopbackError::PortInUse(_) => ErrorCode::Conflict,
                    _ => ErrorCode::Invalid,
                };
                Self::new(code, capitalize(&l.to_string()))
            }
        }
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

pub fn list_accounts(state: &AppState) -> ApiResult<Vec<ConnectedAccount>> {
    Ok(accounts::list_active(&*db(state)?)?)
}

/// Interactive Bluesky sign-in. Refuses before any network traffic if the keychain is
/// unavailable (fail closed). A newer attempt cancels an older one.
pub async fn connect_bluesky(state: &AppState, browser: &dyn Browser, handle: String) -> ApiResult<ConnectedAccount> {
    let secrets = secrets(state)?.clone();
    let cancel = CancellationToken::new();
    {
        let mut slot = state.connect_cancel.lock().map_err(|_| ApiError::internal())?;
        if let Some(old) = slot.replace(cancel.clone()) {
            old.cancel();
        }
    }
    let result = bsky_auth::connect(
        &state.http,
        &state.atproto,
        &state.nonces,
        browser,
        &state.loopback,
        cancel.clone(),
        &handle,
    )
    .await;
    // Ours is finished; clear the slot unless a newer attempt replaced it.
    cancel.cancel();
    if let Ok(mut slot) = state.connect_cancel.lock() {
        if slot.as_ref().is_some_and(CancellationToken::is_cancelled) {
            *slot = None;
        }
    }
    let connected = result?;
    let mut db = db(state)?;
    Ok(bsky_auth::save(&mut db, secrets.as_ref(), &connected)?)
}

pub fn cancel_connect(state: &AppState) {
    if let Ok(mut slot) = state.connect_cancel.lock() {
        if let Some(token) = slot.take() {
            token.cancel();
        }
    }
}

pub async fn disconnect_account(state: &AppState, id: Uuid) -> ApiResult<()> {
    let secrets = secrets(state)?.clone();
    Ok(bsky_auth::disconnect(&state.http, &state.nonces, &state.db, secrets.as_ref(), id).await?)
}

/// Validate, probe with ffprobe (per Settings), and store a source video.
pub async fn add_video(state: &AppState, path: String) -> ApiResult<Video> {
    let path = probe::validate_source_path(&path)?;
    let settings = settings::load(&*db(state)?)?;
    let search = Search {
        source: settings.ffmpeg_source,
        custom_ffmpeg: settings.ffmpeg_path.as_deref(),
        path_env: state.path_env.as_deref(),
        bundled_dir: state.bundled_dir.as_deref(),
    };
    let ffprobe = locate(Tool::Ffprobe, &search)?;
    let media = probe::probe(&ffprobe, &path).await?;
    Ok(videos::insert(&*db(state)?, &path, &media)?)
}

pub fn list_videos(state: &AppState) -> ApiResult<Vec<Video>> {
    Ok(videos::list(&*db(state)?)?)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishInput {
    pub video_id: Uuid,
    pub account_ids: Vec<Uuid>,
    pub text: String,
    pub alt: Option<String>,
}

/// Validate for every target, then create pending jobs. The caller spawns the runners.
pub fn publish_now(state: &AppState, input: PublishInput) -> ApiResult<Vec<Job>> {
    let mut db = db(state)?;
    let video = videos::get(&db, input.video_id)?;
    let alt = input.alt.map(|a| a.trim().to_owned()).filter(|a| !a.is_empty());
    for id in &input.account_ids {
        let account = accounts::get(&db, *id)?;
        if account.platform != PlatformId::Bluesky {
            return Err(ApiError::new(
                ErrorCode::Invalid,
                format!("Publishing to {} is not available yet.", account.handle),
            ));
        }
    }
    let issues = post::validate(&input.text, alt.as_deref(), &video.media_info());
    if !issues.is_empty() {
        return Err(ApiError::new(ErrorCode::Invalid, issues.join(" ")));
    }
    let meta = ResolvedMetadata {
        text: input.text,
        alt,
        ..Default::default()
    };
    let targets: Vec<_> = input.account_ids.iter().map(|id| (*id, meta.clone())).collect();
    Ok(jobs::create_now(&mut db, input.video_id, &targets)?)
}

pub fn list_jobs(state: &AppState) -> ApiResult<Vec<Job>> {
    Ok(jobs::list(&*db(state)?)?)
}

pub fn retry_job(state: &AppState, id: Uuid) -> ApiResult<Job> {
    let db = db(state)?;
    jobs::retry(&db, id)?;
    Ok(jobs::get(&db, id)?)
}

/// The published post's web address. Only `https://bsky.app/` links are ever opened.
pub fn post_url(state: &AppState, id: Uuid) -> ApiResult<Url> {
    let job = jobs::get(&*db(state)?, id)?;
    let raw = job
        .remote_url
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "This job has not been published yet."))?;
    Url::parse(&raw)
        .ok()
        .filter(|u| u.scheme() == "https" && u.host_str() == Some("bsky.app") && u.port().is_none())
        .ok_or_else(|| ApiError::new(ErrorCode::Invalid, "The post link is not a Bluesky address."))
}

pub fn runner_ctx(state: &AppState) -> ApiResult<RunnerCtx> {
    Ok(RunnerCtx {
        db: state.db.clone(),
        secrets: secrets(state)?.clone(),
        http: state.http.clone(),
        nonces: state.nonces.clone(),
        endpoints: state.bluesky.clone(),
        poll: state.poll,
        youtube: state.youtube.clone(),
    })
}

/// On launch: requeue interrupted jobs and return every pending job id to run, oldest first.
pub fn resume_jobs(state: &AppState) -> ApiResult<Vec<Uuid>> {
    let db = db(state)?;
    jobs::recover_interrupted(&db)?;
    let mut ids: Vec<Uuid> = jobs::list(&db)?
        .into_iter()
        .filter(|j| j.status == JobStatus::Pending)
        .map(|j| j.id)
        .collect();
    ids.reverse();
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fanout_core::accounts::{AccountTokens, NewAccount};
    use fanout_core::db::Db;
    use fanout_core::media::probe::{MediaInfo, VideoStream};
    use fanout_core::oauth::browser::testing::RecordingBrowser;
    use fanout_core::secrets::{MemorySecretStore, SecretStore, SecretString};
    use fanout_core::settings::{AppSettings, FfmpegSource};
    use std::path::Path;
    use std::sync::Arc;

    fn state() -> AppState {
        let mem: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::new());
        AppState::with_parts(Db::open_in_memory().unwrap(), Ok(mem))
    }

    fn account(st: &AppState, did: &str) -> Uuid {
        let mut guard = st.db.lock().unwrap();
        let secrets = st.secrets.as_ref().unwrap();
        let new = NewAccount {
            platform: PlatformId::Bluesky,
            credential_id: None,
            remote_account_id: did.into(),
            handle: format!("{}.test", did.rsplit(':').next().unwrap()),
            display_name: None,
            server_url: Some("https://pds.example".into()),
            scopes_granted: vec!["atproto".into()],
            access_expires_at: None,
            refresh_expires_at: None,
        };
        let tokens = AccountTokens {
            access: SecretString::new("t"),
            refresh: None,
            dpop_key: None,
            app_password: None,
        };
        accounts::upsert_connected(&mut guard, secrets.as_ref(), new, &tokens)
            .unwrap()
            .id
    }

    fn video(st: &AppState, duration_ms: u64) -> Uuid {
        let media = MediaInfo {
            size_bytes: 100,
            duration_ms: Some(duration_ms),
            container: "mp4".into(),
            video: Some(VideoStream {
                codec: "h264".into(),
                width: 1080,
                height: 1920,
                rotation: 0,
                fps: Some(30.0),
            }),
            audio: None,
        };
        videos::insert(&st.db.lock().unwrap(), Path::new("/v/clip.mp4"), &media)
            .unwrap()
            .id
    }

    fn input(video_id: Uuid, account_ids: Vec<Uuid>, text: &str) -> PublishInput {
        PublishInput {
            video_id,
            account_ids,
            text: text.into(),
            alt: None,
        }
    }

    #[test]
    fn auth_errors_map_to_ui_codes_without_details_leaking() {
        let code = |e: AuthError| ApiError::from(e).code;
        assert_eq!(code(AuthError::Invalid("bad handle".into())), ErrorCode::Invalid);
        assert_eq!(code(AuthError::Network("bsky.social".into())), ErrorCode::Network);
        assert_eq!(code(AuthError::Protocol("x".into())), ErrorCode::Remote);
        assert_eq!(code(AuthError::InvalidGrant), ErrorCode::Invalid);
        assert_eq!(code(AuthError::Loopback(LoopbackError::Canceled)), ErrorCode::Canceled);
        assert_eq!(
            code(AuthError::Loopback(LoopbackError::PortInUse(53682))),
            ErrorCode::Conflict
        );
        assert_eq!(code(AuthError::Loopback(LoopbackError::Timeout)), ErrorCode::Invalid);
        let msg = ApiError::from(AuthError::Network("bsky.social".into())).message;
        assert!(msg.contains("bsky.social") && msg.contains("internet"), "{msg}");
    }

    #[tokio::test]
    async fn connect_fails_closed_without_keychain_and_before_any_browser() {
        let st = AppState::with_parts(Db::open_in_memory().unwrap(), Err("no secret service".into()));
        let browser = RecordingBrowser::default();
        let e = connect_bluesky(&st, &browser, "alice.bsky.social".into())
            .await
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::KeychainUnavailable);
        assert!(browser.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn connect_rejects_bad_handles_and_reports_unreachable_servers() {
        let mut st = state();
        let browser = RecordingBrowser::default();
        assert_eq!(
            connect_bluesky(&st, &browser, "not a handle".into())
                .await
                .unwrap_err()
                .code,
            ErrorCode::Invalid
        );
        st.atproto.handle_resolver = Url::parse("http://127.0.0.1:9").unwrap();
        st.atproto.allow_insecure = true;
        assert_eq!(
            connect_bluesky(&st, &browser, "alice.test".into())
                .await
                .unwrap_err()
                .code,
            ErrorCode::Network
        );
        assert!(
            st.connect_cancel.lock().unwrap().is_none(),
            "finished attempts clear their cancel token"
        );
        cancel_connect(&st);
    }

    #[test]
    fn cancel_connect_cancels_the_active_attempt() {
        let st = state();
        let token = CancellationToken::new();
        *st.connect_cancel.lock().unwrap() = Some(token.clone());
        cancel_connect(&st);
        assert!(token.is_cancelled());
    }

    #[tokio::test]
    async fn list_and_disconnect_accounts() {
        let st = state();
        let id = account(&st, "did:plc:a");
        assert_eq!(list_accounts(&st).unwrap().len(), 1);
        disconnect_account(&st, id).await.unwrap();
        assert!(list_accounts(&st).unwrap().is_empty());
        assert_eq!(
            disconnect_account(&st, Uuid::nil()).await.unwrap_err().code,
            ErrorCode::NotFound
        );
    }

    #[tokio::test]
    async fn add_video_validates_path_and_reports_missing_ffprobe() {
        let st = state();
        assert_eq!(
            add_video(&st, "relative.mp4".into()).await.unwrap_err().code,
            ErrorCode::Invalid
        );
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("clip.mp4");
        std::fs::write(&file, b"x").unwrap();
        {
            let mut guard = st.db.lock().unwrap();
            let s = AppSettings {
                ffmpeg_source: FfmpegSource::Custom,
                ffmpeg_path: Some("/nope/ffmpeg".into()),
                ..Default::default()
            };
            settings::save(&mut guard, &s).unwrap();
        }
        let e = add_video(&st, file.to_string_lossy().into_owned()).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
        assert!(list_videos(&st).unwrap().is_empty());
    }

    #[tokio::test]
    async fn add_video_probes_real_files() {
        if std::env::var("FANOUT_FFMPEG_TEST").ok().as_deref() != Some("1") {
            return;
        }
        let st = state();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("clip.mp4");
        let ok = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x120:rate=10:duration=1",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&out)
            .status()
            .unwrap();
        assert!(ok.success());
        let v = add_video(&st, out.to_string_lossy().into_owned()).await.unwrap();
        assert_eq!((v.width, v.height), (Some(160), Some(120)));
        assert_eq!(list_videos(&st).unwrap().len(), 1);
    }

    #[test]
    fn publish_now_validates_before_creating_jobs() {
        let st = state();
        let (a, v) = (account(&st, "did:plc:a"), video(&st, 5_000));
        let e = publish_now(&st, input(v, vec![a], &"x".repeat(301))).unwrap_err();
        assert_eq!(e.code, ErrorCode::Invalid);
        assert!(e.message.contains("300"));
        let too_long = video(&st, 11 * 60 * 1000);
        assert_eq!(
            publish_now(&st, input(too_long, vec![a], "ok")).unwrap_err().code,
            ErrorCode::Invalid
        );
        assert_eq!(
            publish_now(&st, input(v, vec![], "ok")).unwrap_err().code,
            ErrorCode::Invalid
        );
        assert!(list_jobs(&st).unwrap().is_empty());
    }

    #[test]
    fn publish_now_creates_pending_jobs() {
        let st = state();
        let (a, b, v) = (account(&st, "did:plc:a"), account(&st, "did:plc:b"), video(&st, 5_000));
        let jobs = publish_now(&st, input(v, vec![a, b], "Hello #fanout")).unwrap();
        assert_eq!(jobs.len(), 2);
        assert!(jobs.iter().all(|j| j.status == JobStatus::Pending));
        assert_eq!(list_jobs(&st).unwrap().len(), 2);
        assert_eq!(resume_jobs(&st).unwrap().len(), 2);
    }

    #[test]
    fn retry_and_post_url_follow_job_state() {
        let st = state();
        let (a, v) = (account(&st, "did:plc:a"), video(&st, 5_000));
        let job = publish_now(&st, input(v, vec![a], "hi")).unwrap().remove(0);
        assert_eq!(retry_job(&st, job.id).unwrap_err().code, ErrorCode::Conflict);
        assert_eq!(post_url(&st, job.id).unwrap_err().code, ErrorCode::NotFound);
        {
            let guard = st.db.lock().unwrap();
            jobs::claim(&guard, job.id).unwrap();
            jobs::mark_error(
                &guard,
                job.id,
                &fanout_core::adapters::PublishError::Transient("x".into()),
            )
            .unwrap();
        }
        assert_eq!(retry_job(&st, job.id).unwrap().status, JobStatus::Pending);
        {
            let guard = st.db.lock().unwrap();
            jobs::claim(&guard, job.id).unwrap();
            jobs::mark_published(&guard, job.id, "at://x", "https://bsky.app/profile/did:plc:a/post/k").unwrap();
        }
        assert_eq!(
            post_url(&st, job.id).unwrap().as_str(),
            "https://bsky.app/profile/did:plc:a/post/k"
        );
    }

    #[test]
    fn post_url_refuses_non_bluesky_links() {
        let st = state();
        let (a, v) = (account(&st, "did:plc:a"), video(&st, 5_000));
        let job = publish_now(&st, input(v, vec![a], "hi")).unwrap().remove(0);
        {
            let guard = st.db.lock().unwrap();
            jobs::claim(&guard, job.id).unwrap();
            jobs::mark_published(&guard, job.id, "at://x", "javascript:alert(1)").unwrap();
        }
        assert_eq!(post_url(&st, job.id).unwrap_err().code, ErrorCode::Invalid);
    }

    #[test]
    fn runner_ctx_requires_keychain_and_resume_requeues_interrupted() {
        let none = AppState::with_parts(Db::open_in_memory().unwrap(), Err("x".into()));
        assert_eq!(runner_ctx(&none).err().unwrap().code, ErrorCode::KeychainUnavailable);
        let st = state();
        assert!(runner_ctx(&st).is_ok());
        let (a, v) = (account(&st, "did:plc:a"), video(&st, 5_000));
        let job = publish_now(&st, input(v, vec![a], "hi")).unwrap().remove(0);
        jobs::claim(&st.db.lock().unwrap(), job.id).unwrap();
        assert_eq!(resume_jobs(&st).unwrap(), vec![job.id]);
        assert_eq!(
            jobs::get(&st.db.lock().unwrap(), job.id).unwrap().status,
            JobStatus::Pending
        );
    }
}
