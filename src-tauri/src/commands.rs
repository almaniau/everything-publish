//! Thin `#[tauri::command]` wrappers. Logic lives in [`crate::api`] and [`crate::publishing`];
//! this file adds only window glue (system browser, file dialog) and background task spawning.

use crate::api::{self, ApiError, ApiResult, CredentialInput, ErrorCode, KeychainStatus};
use crate::publishing::{self, ManualPostView, PublishInput};
use crate::state::AppState;
use fanout_core::accounts::ConnectedAccount;
use fanout_core::catalog::PlatformInfo;
use fanout_core::credentials::ClientCredential;
use fanout_core::jobs::Job;
use fanout_core::oauth::browser::Browser;
use fanout_core::platform::PlatformId;
use fanout_core::runner::{self, RunnerCtx};
use fanout_core::settings::AppSettings;
use fanout_core::videos::Video;
use std::sync::Arc;
use tauri::{AppHandle, Runtime, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use url::Url;
use uuid::Uuid;

/// Opens URLs in the user's default browser (RFC 8252: never an embedded web view).
struct SystemBrowser<R: Runtime>(AppHandle<R>);

impl<R: Runtime> Browser for SystemBrowser<R> {
    fn open(&self, url: &Url) -> Result<(), String> {
        self.0
            .opener()
            .open_url(url.as_str(), None::<&str>)
            .map_err(|e| e.to_string())
    }
}

/// Run each job in the background. A job another task already claimed is skipped by the runner.
pub(crate) fn spawn_jobs(ctx: RunnerCtx, ids: Vec<Uuid>) {
    let ctx = Arc::new(ctx);
    for id in ids {
        let ctx = ctx.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = runner::run_job(&ctx, id).await {
                tracing::error!(job = %id, error = %e, "publish job stopped");
            }
        });
    }
}

#[tauri::command]
pub fn keychain_status(state: State<'_, AppState>) -> KeychainStatus {
    api::keychain_status(&state)
}

#[tauri::command]
pub fn platform_catalog() -> Vec<PlatformInfo> {
    api::platform_catalog()
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> ApiResult<AppSettings> {
    api::get_settings(&state)
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: AppSettings) -> ApiResult<AppSettings> {
    api::save_settings(&state, settings)
}

#[tauri::command]
pub fn list_credentials(state: State<'_, AppState>) -> ApiResult<Vec<ClientCredential>> {
    api::list_credentials(&state)
}

#[tauri::command]
pub fn create_credential(state: State<'_, AppState>, input: CredentialInput) -> ApiResult<ClientCredential> {
    api::create_credential(&state, input)
}

#[tauri::command]
pub fn set_credential_secret(
    state: State<'_, AppState>,
    id: Uuid,
    secret: Option<String>,
) -> ApiResult<ClientCredential> {
    api::set_credential_secret(&state, id, secret)
}

#[tauri::command]
pub fn delete_credential(state: State<'_, AppState>, id: Uuid) -> ApiResult<()> {
    api::delete_credential(&state, id)
}

#[tauri::command]
pub fn list_accounts(state: State<'_, AppState>) -> ApiResult<Vec<ConnectedAccount>> {
    publishing::list_accounts(&state)
}

#[tauri::command]
pub async fn connect_bluesky<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    handle: String,
) -> ApiResult<ConnectedAccount> {
    publishing::connect_bluesky(&state, &SystemBrowser(app), handle).await
}

#[tauri::command]
pub async fn connect_youtube<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    credential_id: Option<Uuid>,
) -> ApiResult<ConnectedAccount> {
    publishing::connect_youtube(&state, &SystemBrowser(app), credential_id).await
}

#[tauri::command]
pub async fn connect_tiktok<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    credential_id: Option<Uuid>,
) -> ApiResult<ConnectedAccount> {
    publishing::connect_tiktok(&state, &SystemBrowser(app), credential_id).await
}

#[tauri::command]
pub fn sign_in_setup(state: State<'_, AppState>) -> publishing::SignInSetup {
    publishing::sign_in_setup(&state)
}

#[tauri::command]
pub fn cancel_connect(state: State<'_, AppState>) {
    publishing::cancel_connect(&state);
}

#[tauri::command]
pub async fn disconnect_account(state: State<'_, AppState>, id: Uuid) -> ApiResult<()> {
    publishing::disconnect_account(&state, id).await
}

/// Native file picker, then probe and store. `None` when the user closes the dialog.
/// The UI never supplies a path itself.
#[tauri::command]
pub async fn choose_video<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>) -> ApiResult<Option<Video>> {
    let dialog = app.dialog().clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        dialog
            .file()
            .set_title("Choose a video")
            .add_filter("Video", &["mp4", "m4v", "mov", "webm", "mkv", "mpg", "mpeg"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| ApiError::internal())?;
    let Some(file) = picked else { return Ok(None) };
    let path = file
        .into_path()
        .map_err(|_| ApiError::new(ErrorCode::Invalid, "That file cannot be opened."))?;
    publishing::add_video(&state, path.to_string_lossy().into_owned())
        .await
        .map(Some)
}

#[tauri::command]
pub fn list_videos(state: State<'_, AppState>) -> ApiResult<Vec<Video>> {
    publishing::list_videos(&state)
}

/// Fails closed before creating jobs when the keychain is unavailable.
#[tauri::command]
pub fn publish_now(state: State<'_, AppState>, input: PublishInput) -> ApiResult<Vec<Job>> {
    let ctx = publishing::runner_ctx(&state)?;
    let jobs = publishing::publish_now(&state, input)?;
    spawn_jobs(ctx, publishing::runnable(&jobs));
    Ok(jobs)
}

#[tauri::command]
pub fn list_jobs(state: State<'_, AppState>) -> ApiResult<Vec<Job>> {
    publishing::list_jobs(&state)
}

#[tauri::command]
pub fn retry_job(state: State<'_, AppState>, id: Uuid) -> ApiResult<Job> {
    let ctx = publishing::runner_ctx(&state)?;
    let job = publishing::retry_job(&state, id)?;
    spawn_jobs(ctx, vec![job.id]);
    Ok(job)
}

/// Open a published post in the browser. Only `https://bsky.app/` links pass.
#[tauri::command]
pub fn open_post<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>, id: Uuid) -> ApiResult<()> {
    let url = publishing::post_url(&state, id)?;
    SystemBrowser(app)
        .open(&url)
        .map_err(|_| ApiError::new(ErrorCode::Internal, "Could not open your web browser."))
}

#[tauri::command]
pub fn add_manual_account(
    state: State<'_, AppState>,
    platform: PlatformId,
    handle: String,
) -> ApiResult<ConnectedAccount> {
    publishing::add_manual_account(&state, platform, handle)
}

/// The caption of a waiting manual post. The UI copies it before Instagram opens, because
/// the clipboard refuses writes once another window has focus.
#[tauri::command]
pub fn manual_caption(state: State<'_, AppState>, id: Uuid) -> ApiResult<ManualPostView> {
    let post = publishing::manual_post(&state, id)?;
    Ok(ManualPostView { caption: post.caption })
}

/// Hand a manual post over: open Instagram in the browser and show the video in Explorer.
#[tauri::command]
pub fn start_manual_post<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>, id: Uuid) -> ApiResult<()> {
    let post = publishing::manual_post(&state, id)?;
    SystemBrowser(app.clone())
        .open(&post.open)
        .map_err(|_| ApiError::new(ErrorCode::Internal, "Could not open your web browser."))?;
    if app.opener().reveal_item_in_dir(&post.file).is_err() {
        tracing::warn!("could not show the video file in the file manager");
    }
    Ok(())
}

#[tauri::command]
pub fn mark_posted(state: State<'_, AppState>, id: Uuid, url: Option<String>) -> ApiResult<Job> {
    publishing::mark_posted(&state, id, url)
}
