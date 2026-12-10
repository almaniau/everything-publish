//! Thin `#[tauri::command]` wrappers. All logic lives in [`crate::api`].

use crate::api::{self, ApiResult, CredentialInput, KeychainStatus};
use crate::state::AppState;
use fanout_core::catalog::PlatformInfo;
use fanout_core::credentials::ClientCredential;
use fanout_core::settings::AppSettings;
use tauri::State;
use uuid::Uuid;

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
