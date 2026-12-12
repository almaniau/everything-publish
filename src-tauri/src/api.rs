//! Command logic behind the IPC layer. Plain functions over [`AppState`] so
//! they are tested without a window. Errors reaching the UI never carry secrets
//! or internal details.

use crate::state::AppState;
use fanout_core::catalog::{self, PlatformInfo};
use fanout_core::credentials::{self, ClientCredential, NewClientCredential};
use fanout_core::db::Db;
use fanout_core::platform::PlatformId;
use fanout_core::secrets::{SecretError, SecretStore, SecretString};
use fanout_core::settings::{self, AppSettings};
use fanout_core::CoreError;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, MutexGuard};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotFound,
    Conflict,
    Invalid,
    KeychainUnavailable,
    /// The network or a remote service could not be reached.
    Network,
    /// A remote service answered unexpectedly.
    Remote,
    /// The user canceled (for example a sign-in).
    Canceled,
    Internal,
}

/// Error shape returned to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
}

impl ApiError {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn internal() -> Self {
        Self::new(
            ErrorCode::Internal,
            "Something went wrong. Details are in the log file.",
        )
    }
}

impl From<CoreError> for ApiError {
    fn from(e: CoreError) -> Self {
        match e {
            CoreError::NotFound(_) => Self::new(ErrorCode::NotFound, e.to_string()),
            CoreError::Conflict(m) => Self::new(ErrorCode::Conflict, m),
            CoreError::Invalid(m) => Self::new(ErrorCode::Invalid, m),
            CoreError::Secret(SecretError::Unavailable(m)) => Self::new(
                ErrorCode::KeychainUnavailable,
                format!("The OS keychain is unavailable: {m}"),
            ),
            CoreError::Secret(s @ (SecretError::TooLarge { .. } | SecretError::Empty)) => {
                Self::new(ErrorCode::Invalid, s.to_string())
            }
            other => {
                // Details go to the (redacted) log, never to the UI.
                tracing::error!(error = %other, "command failed");
                Self::internal()
            }
        }
    }
}

pub(crate) fn db(state: &AppState) -> ApiResult<MutexGuard<'_, Db>> {
    state.db.lock().map_err(|_| {
        tracing::error!("database mutex poisoned");
        ApiError::internal()
    })
}

pub(crate) fn secrets(state: &AppState) -> ApiResult<&Arc<dyn SecretStore>> {
    state.secrets.as_ref().map_err(|reason| {
        ApiError::new(
            ErrorCode::KeychainUnavailable,
            format!("The OS keychain is unavailable: {reason}"),
        )
    })
}

/// Blank or whitespace-only input means "no secret". Surrounding whitespace from
/// copy and paste is removed.
fn secret_from(input: Option<String>) -> Option<SecretString> {
    input
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .map(SecretString::new)
}

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeychainStatus {
    pub available: bool,
    pub message: Option<String>,
}

/// Credential form input. The secret arrives once and goes straight to the keychain.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialInput {
    pub platform: PlatformId,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub redirect_port: Option<u16>,
    pub instance_url: Option<String>,
}

pub fn keychain_status(state: &AppState) -> KeychainStatus {
    match &state.secrets {
        Ok(_) => KeychainStatus {
            available: true,
            message: None,
        },
        Err(reason) => KeychainStatus {
            available: false,
            message: Some(reason.clone()),
        },
    }
}

pub fn platform_catalog() -> Vec<PlatformInfo> {
    catalog::all()
}

pub fn get_settings(state: &AppState) -> ApiResult<AppSettings> {
    let db = db(state)?;
    Ok(settings::load(&db)?)
}

pub fn save_settings(state: &AppState, new: AppSettings) -> ApiResult<AppSettings> {
    let mut db = db(state)?;
    settings::save(&mut db, &new)?;
    Ok(settings::load(&db)?)
}

pub fn list_credentials(state: &AppState) -> ApiResult<Vec<ClientCredential>> {
    let db = db(state)?;
    Ok(credentials::list(&db)?)
}

pub fn create_credential(state: &AppState, input: CredentialInput) -> ApiResult<ClientCredential> {
    let secrets = secrets(state)?;
    let new = NewClientCredential {
        platform: input.platform,
        client_id: input.client_id,
        client_secret: secret_from(input.client_secret),
        redirect_mode: None,
        redirect_port: input.redirect_port,
        instance_url: input.instance_url,
    };
    let mut db = db(state)?;
    Ok(credentials::create(&mut db, secrets.as_ref(), new)?)
}

pub fn set_credential_secret(state: &AppState, id: Uuid, secret: Option<String>) -> ApiResult<ClientCredential> {
    let secrets = secrets(state)?;
    let mut db = db(state)?;
    Ok(credentials::set_secret(
        &mut db,
        secrets.as_ref(),
        id,
        secret_from(secret),
    )?)
}

pub fn delete_credential(state: &AppState, id: Uuid) -> ApiResult<()> {
    let secrets = secrets(state)?;
    let mut db = db(state)?;
    Ok(credentials::delete(&mut db, secrets.as_ref(), id)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fanout_core::secrets::{MemorySecretStore, SecretKey};

    fn state() -> (AppState, Arc<MemorySecretStore>) {
        let mem = Arc::new(MemorySecretStore::new());
        let st = AppState::with_parts(
            Db::open_in_memory().expect("db"),
            Ok(mem.clone() as Arc<dyn SecretStore>),
        );
        (st, mem)
    }

    fn no_keychain() -> AppState {
        AppState::with_parts(Db::open_in_memory().expect("db"), Err("no secret service".into()))
    }

    fn yt_input(secret: Option<&str>) -> CredentialInput {
        CredentialInput {
            platform: PlatformId::Youtube,
            client_id: "123.apps.googleusercontent.com".into(),
            client_secret: secret.map(str::to_owned),
            redirect_port: None,
            instance_url: None,
        }
    }

    #[test]
    fn keychain_status_reports_both_states() {
        let (st, _) = state();
        assert_eq!(
            keychain_status(&st),
            KeychainStatus {
                available: true,
                message: None
            }
        );
        let st = no_keychain();
        let s = keychain_status(&st);
        assert!(!s.available);
        assert_eq!(s.message.as_deref(), Some("no secret service"));
    }

    #[test]
    fn settings_round_trip_and_validation_error() {
        let (st, _) = state();
        let mut s = get_settings(&st).expect("get");
        assert_eq!(s, AppSettings::default());
        s.max_upload_concurrency = 2;
        assert_eq!(save_settings(&st, s.clone()).expect("save"), s);
        assert_eq!(get_settings(&st).expect("get"), s);
        s.max_upload_concurrency = 0;
        let err = save_settings(&st, s).expect_err("invalid");
        assert_eq!(err.code, ErrorCode::Invalid);
        assert!(err.message.contains("max_upload_concurrency"));
    }

    #[test]
    fn settings_work_without_keychain() {
        let st = no_keychain();
        assert!(get_settings(&st).is_ok());
    }

    #[test]
    fn create_credential_stores_secret_and_returns_no_secret() {
        let (st, mem) = state();
        let c = create_credential(&st, yt_input(Some("  GOCSPX-abc  "))).expect("create");
        assert!(c.has_secret);
        let json = serde_json::to_string(&c).expect("json");
        assert!(!json.contains("GOCSPX"));
        let stored = mem.get(&SecretKey::ClientSecret(c.id)).expect("get").expect("some");
        assert_eq!(stored.expose(), "GOCSPX-abc", "surrounding whitespace trimmed");
        assert_eq!(list_credentials(&st).expect("list"), vec![c]);
    }

    #[test]
    fn blank_secret_counts_as_missing() {
        let (st, mem) = state();
        let err = create_credential(&st, yt_input(Some("   "))).expect_err("needs secret");
        assert_eq!(err.code, ErrorCode::Invalid);
        assert!(mem.is_empty());
    }

    #[test]
    fn secret_commands_fail_closed_without_keychain() {
        let st = no_keychain();
        let err = create_credential(&st, yt_input(Some("s"))).expect_err("no keychain");
        assert_eq!(err.code, ErrorCode::KeychainUnavailable);
        assert!(list_credentials(&st).expect("list still works").is_empty());
        assert_eq!(
            set_credential_secret(&st, Uuid::now_v7(), None).expect_err("x").code,
            ErrorCode::KeychainUnavailable
        );
        assert_eq!(
            delete_credential(&st, Uuid::now_v7()).expect_err("x").code,
            ErrorCode::KeychainUnavailable
        );
    }

    #[test]
    fn update_and_delete_credential() {
        let (st, mem) = state();
        let c = create_credential(&st, yt_input(Some("one"))).expect("create");
        let c2 = set_credential_secret(&st, c.id, Some("two".into())).expect("rotate");
        assert!(c2.has_secret);
        assert_eq!(
            mem.get(&SecretKey::ClientSecret(c.id)).expect("g").expect("s").expose(),
            "two"
        );
        delete_credential(&st, c.id).expect("delete");
        assert!(mem.is_empty());
        assert_eq!(
            delete_credential(&st, c.id).expect_err("gone").code,
            ErrorCode::NotFound
        );
    }

    #[test]
    fn duplicate_is_conflict() {
        let (st, _) = state();
        create_credential(&st, yt_input(Some("a"))).expect("first");
        assert_eq!(
            create_credential(&st, yt_input(Some("b"))).expect_err("dup").code,
            ErrorCode::Conflict
        );
    }

    #[test]
    fn error_mapping_hides_internals() {
        let e: ApiError = CoreError::Db(rusqlite_error()).into();
        assert_eq!(e.code, ErrorCode::Internal);
        assert!(!e.message.contains("SELECT"), "internal detail leaked: {}", e.message);
        let e: ApiError = CoreError::Secret(SecretError::Unavailable("dbus down".into())).into();
        assert_eq!(e.code, ErrorCode::KeychainUnavailable);
        let e: ApiError = CoreError::Secret(SecretError::TooLarge { len: 3000, max: 2560 }).into();
        assert_eq!(e.code, ErrorCode::Invalid);
        let e: ApiError = CoreError::Secret(SecretError::Empty).into();
        assert_eq!(e.code, ErrorCode::Invalid);
        let e: ApiError = CoreError::Secret(SecretError::Backend("x".into())).into();
        assert_eq!(e.code, ErrorCode::Internal);
        let e: ApiError = CoreError::NotFound("credential 1".into()).into();
        assert_eq!(
            (e.code, e.message.as_str()),
            (ErrorCode::NotFound, "not found: credential 1")
        );
        let e: ApiError = CoreError::Io(std::io::Error::other("disk")).into();
        assert_eq!(e.code, ErrorCode::Internal);
    }

    #[test]
    fn api_error_serializes_for_the_ui() {
        let e = ApiError {
            code: ErrorCode::KeychainUnavailable,
            message: "m".into(),
        };
        assert_eq!(
            serde_json::to_string(&e).expect("json"),
            r#"{"code":"keychain_unavailable","message":"m"}"#
        );
    }

    #[test]
    fn credential_input_rejects_unknown_fields() {
        let bad = r#"{"platform":"youtube","client_id":"a","client_secret":null,"redirect_port":null,"instance_url":null,"access_token":"x"}"#;
        assert!(serde_json::from_str::<CredentialInput>(bad).is_err());
    }

    #[test]
    fn catalog_is_exposed() {
        let catalog = platform_catalog();
        assert_eq!(
            catalog.len(),
            PlatformId::ALL.len() - 1,
            "every platform but Facebook Pages"
        );
        assert!(catalog.iter().all(|p| p.id != PlatformId::FacebookPage));
    }

    fn rusqlite_error() -> fanout_core::db::SqlError {
        fanout_core::db::SqlError::InvalidQuery
    }
}
