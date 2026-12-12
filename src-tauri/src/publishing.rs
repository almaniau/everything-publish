//! Command logic: accounts (Bluesky, YouTube, and TikTok connect, Instagram added by name), videos, and
//! publish jobs.
//! Plain functions over [`AppState`]; `commands.rs` adds the window glue and task spawning.

use fanout_core::accounts::{self, ConnectedAccount};
use fanout_core::adapters::bluesky::auth as bsky_auth;
use fanout_core::adapters::tiktok::auth as tt_auth;
use fanout_core::adapters::youtube::auth as yt_auth;
use fanout_core::adapters::{instagram, registry};
use fanout_core::catalog;
use fanout_core::credentials::{self, NewClientCredential};
use fanout_core::jobs::{self, Job, JobStatus, Privacy, ResolvedMetadata};
use fanout_core::media::locate::{locate, Search, Tool};
use fanout_core::media::probe;
use fanout_core::oauth::atproto::AuthError;
use fanout_core::oauth::browser::Browser;
use fanout_core::oauth::loopback::{CancellationToken, LoopbackError};
use fanout_core::platform::PlatformId;
use fanout_core::runner::RunnerCtx;
use fanout_core::settings;
use fanout_core::videos::{self, Video};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use url::Url;
use uuid::Uuid;

use crate::api::{db, secrets, ApiError, ApiResult, ErrorCode};
use crate::state::{AppState, BuiltinClient};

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
    let cancel = begin_connect(state)?;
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
    end_connect(state, &cancel);
    let connected = result?;
    let mut db = db(state)?;
    Ok(bsky_auth::save(&mut db, secrets.as_ref(), &connected)?)
}

/// Which sign-ins are built into this copy of Fanout (no developer setup needed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SignInSetup {
    pub youtube: bool,
    pub tiktok: bool,
}

pub fn sign_in_setup(state: &AppState) -> SignInSetup {
    SignInSetup {
        youtube: state.google_client.is_some(),
        tiktok: state.tiktok_client.is_some(),
    }
}

fn builtin_client(state: &AppState, platform: PlatformId) -> ApiResult<Option<&BuiltinClient>> {
    match platform {
        PlatformId::Youtube => Ok(state.google_client.as_ref()),
        PlatformId::Tiktok => Ok(state.tiktok_client.as_ref()),
        other => Err(ApiError::new(
            ErrorCode::Invalid,
            format!("{} has no built-in sign-in.", catalog::info(other).label),
        )),
    }
}

/// The OAuth client to connect with: the one asked for, else the user's own saved client for
/// the platform, else the built-in client (saved once, its secret in the keychain like any
/// other). Fails closed without the keychain.
pub fn client_for(state: &AppState, platform: PlatformId, requested: Option<Uuid>) -> ApiResult<Uuid> {
    let builtin = builtin_client(state, platform)?;
    if let Some(id) = requested {
        return Ok(id);
    }
    let mut db = db(state)?;
    if let Some(own) = credentials::list(&db)?.into_iter().find(|c| c.platform == platform) {
        return Ok(own.id);
    }
    let Some(builtin) = builtin else {
        let (label, kind) = match platform {
            PlatformId::Youtube => ("YouTube", "a Google client"),
            _ => ("TikTok", "a TikTok client"),
        };
        return Err(ApiError::new(
            ErrorCode::NotFound,
            format!("{label} sign-in is not built into this copy of Fanout. Add {kind} in Settings first."),
        ));
    };
    let secrets = secrets(state)?;
    let saved = credentials::create(
        &mut db,
        secrets.as_ref(),
        NewClientCredential {
            platform,
            client_id: builtin.client_id.clone(),
            client_secret: Some(builtin.client_secret.clone()),
            redirect_mode: None,
            redirect_port: None,
            instance_url: None,
        },
    )?;
    Ok(saved.id)
}

/// Interactive YouTube sign-in. Fails closed without the keychain, and checks the credential
/// before opening a browser.
pub async fn connect_youtube(
    state: &AppState,
    browser: &dyn Browser,
    credential_id: Option<Uuid>,
) -> ApiResult<ConnectedAccount> {
    let secrets = secrets(state)?.clone();
    let credential_id = client_for(state, PlatformId::Youtube, credential_id)?;
    let client = yt_auth::load_client(&*db(state)?, secrets.as_ref(), credential_id)?;
    let cancel = begin_connect(state)?;
    let result = yt_auth::connect(
        &state.http,
        &state.youtube,
        &client,
        credential_id,
        browser,
        &state.loopback,
        cancel.clone(),
    )
    .await;
    end_connect(state, &cancel);
    let connected = result?;
    let mut db = db(state)?;
    Ok(yt_auth::save(&mut db, secrets.as_ref(), &connected)?)
}

/// Interactive TikTok sign-in, like [`connect_youtube`].
pub async fn connect_tiktok(
    state: &AppState,
    browser: &dyn Browser,
    credential_id: Option<Uuid>,
) -> ApiResult<ConnectedAccount> {
    let secrets = secrets(state)?.clone();
    let credential_id = client_for(state, PlatformId::Tiktok, credential_id)?;
    let client = tt_auth::load_client(&*db(state)?, secrets.as_ref(), credential_id)?;
    let cancel = begin_connect(state)?;
    let result = tt_auth::connect(
        &state.http,
        &state.tiktok,
        &client,
        credential_id,
        browser,
        &state.loopback,
        cancel.clone(),
    )
    .await;
    end_connect(state, &cancel);
    let connected = result?;
    let mut db = db(state)?;
    Ok(tt_auth::save(&mut db, secrets.as_ref(), &connected)?)
}

/// Add an Instagram account by username for Assisted Manual posting: no sign-in, no developer
/// app, and nothing stored in the keychain.
pub fn add_manual_account(state: &AppState, platform: PlatformId, handle: String) -> ApiResult<ConnectedAccount> {
    if platform != PlatformId::Instagram {
        return Err(ApiError::new(
            ErrorCode::Invalid,
            format!(
                "{} accounts are connected by signing in.",
                catalog::info(platform).label
            ),
        ));
    }
    let name = instagram::username(&handle)?;
    Ok(accounts::add_manual(&mut *db(state)?, platform, &name)?)
}

/// Register a new sign-in attempt, cancelling any older one.
fn begin_connect(state: &AppState) -> ApiResult<CancellationToken> {
    let cancel = CancellationToken::new();
    let mut slot = state.connect_cancel.lock().map_err(|_| ApiError::internal())?;
    if let Some(old) = slot.replace(cancel.clone()) {
        old.cancel();
    }
    Ok(cancel)
}

/// Ours is finished; clear the slot unless a newer attempt replaced it.
fn end_connect(state: &AppState, cancel: &CancellationToken) {
    cancel.cancel();
    if let Ok(mut slot) = state.connect_cancel.lock() {
        if slot.as_ref().is_some_and(CancellationToken::is_cancelled) {
            *slot = None;
        }
    }
}

pub fn cancel_connect(state: &AppState) {
    if let Ok(mut slot) = state.connect_cancel.lock() {
        if let Some(token) = slot.take() {
            token.cancel();
        }
    }
}

/// Revoke at the platform (best effort), then delete the local sign-in and its secrets.
pub async fn disconnect_account(state: &AppState, id: Uuid) -> ApiResult<()> {
    let secrets = secrets(state)?.clone();
    let platform = accounts::get(&*db(state)?, id)?.platform;
    if registry::is_manual(platform) {
        return Ok(accounts::disconnect(&mut *db(state)?, secrets.as_ref(), id)?);
    }
    match platform {
        PlatformId::Youtube => {
            Ok(yt_auth::disconnect(&state.http, &state.youtube, &state.db, secrets.as_ref(), id).await?)
        }
        PlatformId::Tiktok => {
            Ok(tt_auth::disconnect(&state.http, &state.tiktok, &state.db, secrets.as_ref(), id).await?)
        }
        _ => Ok(bsky_auth::disconnect(&state.http, &state.nonces, &state.db, secrets.as_ref(), id).await?),
    }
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
    /// YouTube title.
    #[serde(default)]
    pub title: Option<String>,
    /// YouTube visibility.
    #[serde(default)]
    pub privacy: Option<Privacy>,
    /// YouTube "made for kids" declaration; required, never defaulted.
    #[serde(default)]
    pub made_for_kids: Option<bool>,
}

/// Validate for every target platform with its own rules, then create pending jobs.
/// Nothing is created unless every target passes. The caller spawns the runners.
pub fn publish_now(state: &AppState, input: PublishInput) -> ApiResult<Vec<Job>> {
    let mut db = db(state)?;
    let video = videos::get(&db, input.video_id)?;
    let mut platforms = Vec::new();
    for id in &input.account_ids {
        let platform = accounts::get(&db, *id)?.platform;
        if !registry::can_publish(platform) {
            return Err(ApiError::new(
                ErrorCode::Invalid,
                format!("Publishing to {} is not available yet.", catalog::info(platform).label),
            ));
        }
        if !platforms.contains(&platform) {
            platforms.push(platform);
        }
    }
    let meta = ResolvedMetadata {
        text: input.text,
        alt: trimmed(input.alt),
        title: trimmed(input.title),
        privacy: input.privacy,
        made_for_kids: input.made_for_kids,
    };
    let media = video.media_info();
    let issues: Vec<String> = platforms
        .iter()
        .flat_map(|p| registry::validate(*p, &meta, &media))
        .collect();
    if !issues.is_empty() {
        return Err(ApiError::new(ErrorCode::Invalid, issues.join(" ")));
    }
    let targets: Vec<_> = input.account_ids.iter().map(|id| (*id, meta.clone())).collect();
    Ok(jobs::create_now(&mut db, input.video_id, &targets)?)
}

fn trimmed(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

pub fn list_jobs(state: &AppState) -> ApiResult<Vec<Job>> {
    Ok(jobs::list(&*db(state)?)?)
}

pub fn retry_job(state: &AppState, id: Uuid) -> ApiResult<Job> {
    let db = db(state)?;
    jobs::retry(&db, id)?;
    Ok(jobs::get(&db, id)?)
}

/// The post's web address. Only https links on the job platform's own hosts are opened.
pub fn post_url(state: &AppState, id: Uuid) -> ApiResult<Url> {
    let job = jobs::get(&*db(state)?, id)?;
    let raw = job
        .remote_url
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "This job has not been published yet."))?;
    let hosts = job
        .platform
        .parse::<PlatformId>()
        .map(registry::post_hosts)
        .unwrap_or(&[]);
    Url::parse(&raw)
        .ok()
        .filter(|u| u.scheme() == "https" && u.port().is_none() && u.host_str().is_some_and(|h| hosts.contains(&h)))
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::Invalid,
                "The post link does not point at the platform's website.",
            )
        })
}

/// What the user needs to post an Assisted Manual job: the caption to paste, the page to open,
/// and the video file to show in Explorer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualPost {
    pub caption: String,
    pub open: Url,
    pub file: PathBuf,
}

/// The part of [`ManualPost`] the UI receives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManualPostView {
    pub caption: String,
}

/// A manual job, refusing automatic platforms and jobs that are no longer waiting.
fn waiting_manual_job(db: &fanout_core::db::Db, id: Uuid) -> ApiResult<Job> {
    let job = jobs::get(db, id)?;
    if !job.platform.parse().is_ok_and(registry::is_manual) {
        return Err(ApiError::new(ErrorCode::Invalid, "Fanout posts this one for you."));
    }
    if job.status != JobStatus::Pending {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            "This post is not waiting for you to post it.",
        ));
    }
    Ok(job)
}

/// The caption to paste by hand: for a manual post waiting for the user, or for a TikTok
/// draft (TikTok's inbox upload carries no caption).
pub fn caption(state: &AppState, id: Uuid) -> ApiResult<String> {
    let db = db(state)?;
    let job = jobs::get(&db, id)?;
    if job.platform.parse() == Ok(PlatformId::Tiktok) {
        return Ok(job.metadata.text);
    }
    Ok(waiting_manual_job(&db, id)?.metadata.text)
}

pub fn manual_post(state: &AppState, id: Uuid) -> ApiResult<ManualPost> {
    let db = db(state)?;
    let job = waiting_manual_job(&db, id)?;
    let video = videos::get(&db, job.video_id)?;
    let open = Url::parse("https://www.instagram.com/").map_err(|_| ApiError::internal())?;
    Ok(ManualPost {
        caption: job.metadata.text,
        open,
        file: PathBuf::from(video.source_path),
    })
}

/// The user posted a manual job. `url` is the reel link they pasted, if any; otherwise their
/// profile is recorded.
pub fn mark_posted(state: &AppState, id: Uuid, url: Option<String>) -> ApiResult<Job> {
    let db = db(state)?;
    let job = waiting_manual_job(&db, id)?;
    let handle = accounts::get(&db, job.account_id)?.handle;
    let link = instagram::posted_url(&handle, url.as_deref())?;
    jobs::mark_posted(&db, id, &link)?;
    Ok(jobs::get(&db, id)?)
}

/// Jobs the runner should take: everything but Assisted Manual jobs.
pub fn runnable(jobs: &[Job]) -> Vec<Uuid> {
    jobs.iter()
        .filter(|j| !j.platform.parse().is_ok_and(registry::is_manual))
        .map(|j| j.id)
        .collect()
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
        tiktok: state.tiktok.clone(),
    })
}

/// On launch: requeue interrupted jobs and return every pending job id to run, oldest first.
pub fn resume_jobs(state: &AppState) -> ApiResult<Vec<Uuid>> {
    let db = db(state)?;
    jobs::recover_interrupted(&db)?;
    let pending: Vec<Job> = jobs::list(&db)?
        .into_iter()
        .filter(|j| j.status == JobStatus::Pending)
        .collect();
    let mut ids = runnable(&pending);
    ids.reverse();
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fanout_core::accounts::{AccountTokens, NewAccount};
    use fanout_core::adapters::tiktok::Endpoints as TiktokEndpoints;
    use fanout_core::adapters::youtube::Endpoints as YoutubeEndpoints;
    use fanout_core::db::Db;
    use fanout_core::media::probe::{MediaInfo, VideoStream};
    use fanout_core::oauth::browser::testing::CallbackBrowser;
    use fanout_core::oauth::browser::testing::RecordingBrowser;
    use fanout_core::secrets::SecretKey;
    use fanout_core::secrets::{MemorySecretStore, SecretStore, SecretString};
    use fanout_core::settings::{AppSettings, FfmpegSource};
    use serde_json::json;
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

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
            title: None,
            privacy: None,
            made_for_kids: None,
        }
    }

    fn yt_input(video_id: Uuid, account_ids: Vec<Uuid>, text: &str) -> PublishInput {
        PublishInput {
            title: Some("  My short ".into()),
            privacy: Some(Privacy::Unlisted),
            made_for_kids: Some(false),
            ..input(video_id, account_ids, text)
        }
    }

    fn account_on(st: &AppState, platform: PlatformId, remote: &str) -> Uuid {
        let cred = Some(credential_for(st, platform, Some("s")));
        let mut guard = st.db.lock().unwrap();
        let secrets = st.secrets.as_ref().unwrap();
        let new = NewAccount {
            platform,
            credential_id: cred,
            remote_account_id: remote.into(),
            handle: format!("@{remote}"),
            display_name: None,
            server_url: None,
            scopes_granted: vec![],
            access_expires_at: None,
            refresh_expires_at: None,
        };
        let tokens = AccountTokens {
            access: SecretString::new("ya29.access"),
            refresh: Some(SecretString::new("1//refresh")),
            dpop_key: None,
            app_password: None,
        };
        accounts::upsert_connected(&mut guard, secrets.as_ref(), new, &tokens)
            .unwrap()
            .id
    }

    fn youtube_credential(st: &AppState, secret: Option<&str>) -> Uuid {
        credential_for(st, PlatformId::Youtube, secret)
    }

    /// One credential per platform: reuse it if it already exists.
    fn credential_for(st: &AppState, platform: PlatformId, secret: Option<&str>) -> Uuid {
        let mut guard = st.db.lock().unwrap();
        if let Some(c) = credentials::list(&guard)
            .unwrap()
            .into_iter()
            .find(|c| c.platform == platform)
        {
            return c.id;
        }
        let new = NewClientCredential {
            platform,
            client_id: "123.apps.googleusercontent.com".into(),
            client_secret: secret.map(SecretString::new),
            redirect_mode: None,
            redirect_port: (platform == PlatformId::Linkedin).then_some(8765),
            instance_url: None,
        };
        credentials::create(&mut guard, st.secrets.as_ref().unwrap().as_ref(), new)
            .unwrap()
            .id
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

    fn with_google(mut st: AppState) -> AppState {
        st.google_client = BuiltinClient::from_parts(Some("builtin.apps.googleusercontent.com"), Some("GOCSPX-built"));
        st
    }

    #[test]
    fn the_built_in_google_client_is_saved_once_with_its_secret_in_the_keychain() {
        let st = with_google(state());
        let id = client_for(&st, PlatformId::Youtube, None).expect("built-in client");
        assert_eq!(client_for(&st, PlatformId::Youtube, None).expect("again"), id);
        let db = st.db.lock().unwrap();
        let all = credentials::list(&db).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].platform, PlatformId::Youtube);
        assert_eq!(all[0].client_id, "builtin.apps.googleusercontent.com");
        let secret = credentials::read_secret(&db, st.secrets.as_ref().unwrap().as_ref(), id)
            .unwrap()
            .expect("secret in the keychain");
        assert_eq!(secret.expose(), "GOCSPX-built");
    }

    #[test]
    fn your_own_google_client_is_used_before_the_built_in_one() {
        let st = with_google(state());
        let own = youtube_credential(&st, Some("mine"));
        assert_eq!(client_for(&st, PlatformId::Youtube, None).unwrap(), own);
        assert_eq!(credentials::list(&st.db.lock().unwrap()).unwrap().len(), 1);
        let chosen = Uuid::now_v7();
        assert_eq!(client_for(&st, PlatformId::Youtube, Some(chosen)).unwrap(), chosen);
    }

    #[test]
    fn the_built_in_client_fails_closed_without_the_keychain() {
        let st = with_google(AppState::with_parts(
            Db::open_in_memory().unwrap(),
            Err("no secret service".into()),
        ));
        assert_eq!(
            client_for(&st, PlatformId::Youtube, None).unwrap_err().code,
            ErrorCode::KeychainUnavailable
        );
    }

    fn with_tiktok(mut st: AppState) -> AppState {
        st.tiktok_client = BuiltinClient::from_parts(Some("awbuiltinkey"), Some("tt-built-secret"));
        st
    }

    #[test]
    fn sign_in_setup_says_which_sign_ins_are_built_in() {
        let none = sign_in_setup(&state());
        assert!(!none.youtube && !none.tiktok);
        let google = sign_in_setup(&with_google(state()));
        assert!(google.youtube && !google.tiktok);
        let both = sign_in_setup(&with_tiktok(with_google(state())));
        assert!(both.youtube && both.tiktok);
    }

    #[test]
    fn the_built_in_tiktok_client_is_saved_once_and_kept_apart_from_google() {
        let st = with_tiktok(with_google(state()));
        let yt = client_for(&st, PlatformId::Youtube, None).unwrap();
        let tt = client_for(&st, PlatformId::Tiktok, None).unwrap();
        assert_ne!(yt, tt);
        assert_eq!(client_for(&st, PlatformId::Tiktok, None).unwrap(), tt);
        let db = st.db.lock().unwrap();
        let saved = credentials::get(&db, tt).unwrap();
        assert_eq!(
            (saved.platform, saved.client_id.as_str()),
            (PlatformId::Tiktok, "awbuiltinkey")
        );
        let secret = credentials::read_secret(&db, st.secrets.as_ref().unwrap().as_ref(), tt).unwrap();
        assert_eq!(secret.unwrap().expose(), "tt-built-secret");
        assert_eq!(credentials::list(&db).unwrap().len(), 2);
    }

    #[test]
    fn your_own_tiktok_client_is_used_before_the_built_in_one() {
        let st = with_tiktok(state());
        let own = credential_for(&st, PlatformId::Tiktok, Some("mine"));
        assert_eq!(client_for(&st, PlatformId::Tiktok, None).unwrap(), own);
    }

    #[test]
    fn only_youtube_and_tiktok_have_built_in_sign_in() {
        let st = with_tiktok(with_google(state()));
        assert_eq!(
            client_for(&st, PlatformId::Bluesky, None).unwrap_err().code,
            ErrorCode::Invalid
        );
    }

    #[tokio::test]
    async fn without_any_tiktok_client_connect_tiktok_points_to_settings_and_opens_nothing() {
        let st = with_google(state());
        let browser = RecordingBrowser::default();
        let e = connect_tiktok(&st, &browser, None).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
        assert!(
            e.message.contains("TikTok") && e.message.contains("Settings"),
            "{}",
            e.message
        );
        assert!(browser.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn connect_tiktok_fails_closed_without_keychain_and_before_any_browser() {
        let st = with_tiktok(AppState::with_parts(
            Db::open_in_memory().unwrap(),
            Err("no secret service".into()),
        ));
        let browser = RecordingBrowser::default();
        let e = connect_tiktok(&st, &browser, None).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::KeychainUnavailable);
        assert!(browser.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn connect_tiktok_signs_in_with_the_built_in_client_and_saves_the_account() {
        let server = MockServer::start().await;
        let mut st = with_tiktok(state());
        st.tiktok = TiktokEndpoints::local(&server.uri());
        st.loopback.timeout = Duration::from_secs(10);
        Mock::given(path("/v2/oauth/token/"))
            .and(body_string_contains("client_key=awbuiltinkey"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "act.first", "refresh_token": "rft.first", "expires_in": 86400,
                "open_id": "o-1", "scope": "user.info.basic,video.upload", "token_type": "Bearer"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v2/user/info/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": {"user": {"open_id": "o-1", "display_name": "Ann Creates"}},
                "error": {"code": "ok", "message": ""}
            })))
            .mount(&server)
            .await;
        let acct = connect_tiktok(&st, &CallbackBrowser::new("ttcode"), None)
            .await
            .unwrap();
        assert_eq!(
            (acct.platform, acct.handle.as_str()),
            (PlatformId::Tiktok, "Ann Creates")
        );
        assert!(st.connect_cancel.lock().unwrap().is_none());
        let secrets = st.secrets.as_ref().unwrap();
        let refresh = secrets.get(&SecretKey::RefreshToken(acct.id)).unwrap().unwrap();
        assert_eq!(refresh.expose(), "rft.first");
    }

    #[tokio::test]
    async fn disconnect_revokes_tiktok_tokens() {
        let server = MockServer::start().await;
        let mut st = state();
        st.tiktok = TiktokEndpoints::local(&server.uri());
        Mock::given(path("/v2/oauth/revoke/"))
            .and(body_string_contains("token=ya29.access"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .expect(1)
            .mount(&server)
            .await;
        let id = account_on(&st, PlatformId::Tiktok, "o-1");
        disconnect_account(&st, id).await.unwrap();
        assert!(list_accounts(&st).unwrap().is_empty());
    }

    #[tokio::test]
    async fn without_any_google_client_connect_youtube_points_to_settings_and_opens_nothing() {
        let st = state();
        let browser = RecordingBrowser::default();
        let e = connect_youtube(&st, &browser, None).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
        assert!(e.message.contains("Settings"), "{}", e.message);
        assert!(browser.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn connect_youtube_fails_closed_without_keychain_and_before_any_browser() {
        let st = AppState::with_parts(Db::open_in_memory().unwrap(), Err("no secret service".into()));
        let browser = RecordingBrowser::default();
        let e = connect_youtube(&st, &browser, Some(Uuid::now_v7())).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::KeychainUnavailable);
        assert!(browser.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn connect_youtube_needs_saved_google_credentials() {
        let st = state();
        let browser = RecordingBrowser::default();
        let e = connect_youtube(&st, &browser, Some(Uuid::now_v7())).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
        assert!(browser.opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn connect_youtube_signs_in_and_saves_the_channel() {
        let server = MockServer::start().await;
        let mut st = state();
        st.youtube = YoutubeEndpoints::local(&server.uri());
        st.loopback.timeout = Duration::from_secs(10);
        let cred = youtube_credential(&st, Some("gsecret"));
        Mock::given(path("/token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "ya29.first", "refresh_token": "1//first", "expires_in": 3599
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/youtube/v3/channels"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "items": [{"id": "UC1", "snippet": {"title": "My Channel", "customUrl": "@mine"}}]
            })))
            .mount(&server)
            .await;
        let acct = connect_youtube(&st, &CallbackBrowser::new("gcode"), Some(cred))
            .await
            .unwrap();
        assert_eq!(acct.platform, PlatformId::Youtube);
        assert_eq!(acct.handle, "@mine");
        assert!(st.connect_cancel.lock().unwrap().is_none());
        let secrets = st.secrets.as_ref().unwrap();
        assert_eq!(
            secrets
                .get(&SecretKey::RefreshToken(acct.id))
                .unwrap()
                .unwrap()
                .expose(),
            "1//first"
        );
        assert_eq!(list_accounts(&st).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn disconnect_revokes_youtube_tokens_at_google() {
        let server = MockServer::start().await;
        let mut st = state();
        st.youtube = YoutubeEndpoints::local(&server.uri());
        Mock::given(path("/revoke"))
            .and(body_string_contains("1%2F%2Frefresh"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        let id = account_on(&st, PlatformId::Youtube, "UC1");
        disconnect_account(&st, id).await.unwrap();
        assert!(list_accounts(&st).unwrap().is_empty());
    }

    fn instagram(st: &AppState) -> Uuid {
        add_manual_account(st, PlatformId::Instagram, " @Me.Reels ".into())
            .unwrap()
            .id
    }

    fn ig_job(st: &AppState) -> Job {
        let (a, v) = (instagram(st), video(st, 20_000));
        publish_now(st, input(v, vec![a], "New reel #fanout"))
            .unwrap()
            .remove(0)
    }

    #[test]
    fn instagram_is_added_by_username_with_nothing_in_the_keychain() {
        let st = state();
        let acct = add_manual_account(&st, PlatformId::Instagram, " @Me.Reels ".into()).unwrap();
        assert_eq!(
            (acct.platform, acct.handle.as_str()),
            (PlatformId::Instagram, "Me.Reels")
        );
        assert_eq!(list_accounts(&st).unwrap().len(), 1);
        let secrets = st.secrets.as_ref().unwrap();
        assert!(secrets.get(&SecretKey::AccessToken(acct.id)).unwrap().is_none());
        let e = add_manual_account(&st, PlatformId::Instagram, "not valid!".into()).unwrap_err();
        assert_eq!(e.code, ErrorCode::Invalid);
        let e = add_manual_account(&st, PlatformId::Youtube, "mine".into()).unwrap_err();
        assert_eq!(e.code, ErrorCode::Invalid);
    }

    #[tokio::test]
    async fn removing_an_instagram_account_contacts_nobody() {
        let st = state();
        let id = instagram(&st);
        // Bluesky's revoke path would need network and a session; a manual account has neither.
        disconnect_account(&st, id).await.unwrap();
        assert!(list_accounts(&st).unwrap().is_empty());
    }

    #[test]
    fn a_tiktok_draft_hands_over_its_caption_but_other_automatic_posts_do_not() {
        let st = state();
        let v = video(&st, 20_000);
        let tt = account_on(&st, PlatformId::Tiktok, "o-1");
        let job = publish_now(&st, input(v, vec![tt], "Dance #fanout")).unwrap().remove(0);
        assert_eq!(caption(&st, job.id).unwrap(), "Dance #fanout");
        let bsky = account(&st, "did:plc:a");
        let other = publish_now(&st, input(v, vec![bsky], "hi")).unwrap().remove(0);
        assert_eq!(caption(&st, other.id).unwrap_err().code, ErrorCode::Invalid);
        let ig = ig_job(&st);
        assert_eq!(caption(&st, ig.id).unwrap(), "New reel #fanout");
    }

    #[test]
    fn a_manual_post_hands_over_the_caption_the_file_and_instagram() {
        let st = state();
        let job = ig_job(&st);
        let post = manual_post(&st, job.id).unwrap();
        assert_eq!(post.caption, "New reel #fanout");
        assert_eq!(post.open.as_str(), "https://www.instagram.com/");
        assert_eq!(post.file, Path::new("/v/clip.mp4"));
        assert_eq!(
            list_jobs(&st).unwrap()[0].status,
            JobStatus::Pending,
            "still waiting for the user"
        );
    }

    #[test]
    fn only_waiting_manual_jobs_can_be_handed_over_or_marked_posted() {
        let st = state();
        let (a, v) = (account(&st, "did:plc:a"), video(&st, 5_000));
        let bsky = publish_now(&st, input(v, vec![a], "hi")).unwrap().remove(0);
        assert_eq!(manual_post(&st, bsky.id).unwrap_err().code, ErrorCode::Invalid);
        assert_eq!(mark_posted(&st, bsky.id, None).unwrap_err().code, ErrorCode::Invalid);
        let job = ig_job(&st);
        mark_posted(&st, job.id, None).unwrap();
        assert_eq!(manual_post(&st, job.id).unwrap_err().code, ErrorCode::Conflict);
        assert_eq!(mark_posted(&st, job.id, None).unwrap_err().code, ErrorCode::Conflict);
    }

    #[test]
    fn marking_posted_records_the_reel_link_or_the_profile() {
        let st = state();
        let job = ig_job(&st);
        let e = mark_posted(&st, job.id, Some("https://evil.example/reel/A/".into())).unwrap_err();
        assert_eq!(e.code, ErrorCode::Invalid);
        let done = mark_posted(&st, job.id, Some("https://www.instagram.com/reel/A1/".into())).unwrap();
        assert_eq!(done.status, JobStatus::Limited);
        assert_eq!(done.error_code.as_deref(), Some("manual"));
        assert_eq!(
            post_url(&st, job.id).unwrap().as_str(),
            "https://www.instagram.com/reel/A1/"
        );
        let other = ig_job(&st);
        let done = mark_posted(&st, other.id, Some("  ".into())).unwrap();
        assert_eq!(done.remote_url.as_deref(), Some("https://www.instagram.com/Me.Reels/"));
    }

    #[test]
    fn manual_jobs_are_never_handed_to_the_runner() {
        let st = state();
        let ig = ig_job(&st);
        let (a, v) = (account(&st, "did:plc:a"), video(&st, 5_000));
        let bsky = publish_now(&st, input(v, vec![a], "hi")).unwrap().remove(0);
        assert_eq!(resume_jobs(&st).unwrap(), vec![bsky.id]);
        assert_eq!(runnable(&[ig, bsky.clone()]), vec![bsky.id]);
    }

    #[test]
    fn publish_now_requires_youtube_details() {
        let st = state();
        let (a, v) = (account_on(&st, PlatformId::Youtube, "UC1"), video(&st, 20_000));
        let e = publish_now(&st, input(v, vec![a], "desc")).unwrap_err();
        assert_eq!(e.code, ErrorCode::Invalid);
        assert!(e.message.to_lowercase().contains("title"), "{}", e.message);
        assert!(list_jobs(&st).unwrap().is_empty());
    }

    #[test]
    fn publish_now_stores_youtube_details_on_the_job() {
        let st = state();
        let (a, v) = (account_on(&st, PlatformId::Youtube, "UC1"), video(&st, 20_000));
        let job = publish_now(&st, yt_input(v, vec![a], "desc")).unwrap().remove(0);
        assert_eq!(job.platform, "youtube");
        assert_eq!(job.metadata.title.as_deref(), Some("My short"));
        assert_eq!(job.metadata.privacy, Some(Privacy::Unlisted));
        assert_eq!(job.metadata.made_for_kids, Some(false));
    }

    #[test]
    fn publish_now_checks_each_platform_against_its_own_rules() {
        let st = state();
        let yt = account_on(&st, PlatformId::Youtube, "UC1");
        let bsky = account(&st, "did:plc:a");
        let v = video(&st, 20_000);
        let long = "x".repeat(301);
        assert!(publish_now(&st, yt_input(v, vec![yt], &long)).is_ok());
        let e = publish_now(&st, yt_input(v, vec![yt, bsky], &long)).unwrap_err();
        assert!(e.message.contains("300"), "{}", e.message);
        assert_eq!(list_jobs(&st).unwrap().len(), 1, "a rejected batch creates no jobs");
    }

    #[test]
    fn publish_now_refuses_platforms_that_cannot_publish_yet() {
        let st = state();
        let (a, v) = (account_on(&st, PlatformId::Linkedin, "li"), video(&st, 20_000));
        let e = publish_now(&st, yt_input(v, vec![a], "hi")).unwrap_err();
        assert_eq!(e.code, ErrorCode::Invalid);
        assert!(e.message.contains("not available yet"), "{}", e.message);
    }

    #[test]
    fn post_url_opens_youtube_links_only_for_youtube_jobs() {
        let st = state();
        let v = video(&st, 20_000);
        let yt = account_on(&st, PlatformId::Youtube, "UC1");
        let bsky = account(&st, "did:plc:a");
        let finish = |job: Uuid, url: &str, limited: bool| {
            let guard = st.db.lock().unwrap();
            jobs::claim(&guard, job).unwrap();
            if limited {
                jobs::mark_limited(&guard, job, "vid", url, "private_only", "Kept private.").unwrap();
            } else {
                jobs::mark_published(&guard, job, "vid", url).unwrap();
            }
        };
        let short = publish_now(&st, yt_input(v, vec![yt], "d")).unwrap().remove(0).id;
        finish(short, "https://www.youtube.com/shorts/vid", false);
        assert_eq!(
            post_url(&st, short).unwrap().as_str(),
            "https://www.youtube.com/shorts/vid"
        );
        let kept = publish_now(&st, yt_input(v, vec![yt], "d")).unwrap().remove(0).id;
        finish(kept, "https://www.youtube.com/watch?v=vid", true);
        assert!(post_url(&st, kept).is_ok(), "limited posts still have a link");
        let wrong = publish_now(&st, yt_input(v, vec![yt], "d")).unwrap().remove(0).id;
        finish(wrong, "https://bsky.app/profile/x/post/y", false);
        assert_eq!(post_url(&st, wrong).unwrap_err().code, ErrorCode::Invalid);
        let b = publish_now(&st, input(v, vec![bsky], "d")).unwrap().remove(0).id;
        finish(b, "https://www.youtube.com/shorts/vid", false);
        assert_eq!(post_url(&st, b).unwrap_err().code, ErrorCode::Invalid);
    }
}
