//! Process-wide application state shared by all commands.

use fanout_core::adapters::bluesky::api::Endpoints;
use fanout_core::adapters::bluesky::publish::PollPolicy;
use fanout_core::adapters::tiktok::Endpoints as TiktokEndpoints;
use fanout_core::adapters::youtube::Endpoints as YoutubeEndpoints;
use fanout_core::db::Db;
use fanout_core::oauth::atproto::AtprotoConfig;
use fanout_core::oauth::dpop::NonceStore;
use fanout_core::oauth::http::{client, HttpClient};
use fanout_core::oauth::loopback::{CancellationToken, LoopbackConfig};
use fanout_core::secrets::{KeychainSecretStore, SecretStore, SecretString};
use fanout_core::CoreResult;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub struct AppState {
    pub db: Arc<Mutex<Db>>,
    /// `Err` holds why the keychain is unavailable. Secret-dependent commands
    /// refuse to run in that case (fail closed); everything else still works.
    pub secrets: Result<Arc<dyn SecretStore>, String>,
    pub http: HttpClient,
    pub nonces: Arc<NonceStore>,
    pub atproto: AtprotoConfig,
    pub bluesky: Endpoints,
    pub loopback: LoopbackConfig,
    pub poll: PollPolicy,
    pub youtube: YoutubeEndpoints,
    pub tiktok: TiktokEndpoints,
    /// Cancels the sign-in in progress, if any.
    pub connect_cancel: Mutex<Option<CancellationToken>>,
    /// `PATH` captured at startup, for locating ffprobe.
    pub path_env: Option<OsString>,
    /// Folder holding the bundled ffmpeg/ffprobe sidecars (next to the app executable).
    pub bundled_dir: Option<PathBuf>,
    /// Google desktop OAuth client built into this copy of Fanout, if any, so YouTube connects
    /// without a developer setup. Google treats installed-app client secrets as non-confidential.
    pub google_client: Option<BuiltinClient>,
    /// TikTok client built into this copy of Fanout, if any, so TikTok connects in one click.
    pub tiktok_client: Option<BuiltinClient>,
}

/// An OAuth client compiled into the app (from build-time environment variables).
#[derive(Debug, Clone)]
pub struct BuiltinClient {
    pub client_id: String,
    pub client_secret: SecretString,
}

impl BuiltinClient {
    /// Both parts, trimmed and non-empty, or nothing.
    pub fn from_parts(client_id: Option<&str>, client_secret: Option<&str>) -> Option<Self> {
        let id = client_id.map(str::trim).filter(|v| !v.is_empty())?;
        let secret = client_secret.map(str::trim).filter(|v| !v.is_empty())?;
        Some(Self {
            client_id: id.to_owned(),
            client_secret: SecretString::new(secret),
        })
    }

    /// The Google client set at build time by `FANOUT_GOOGLE_CLIENT_ID` and
    /// `FANOUT_GOOGLE_CLIENT_SECRET` (GitHub Actions secrets for the installer build).
    pub fn google_from_build() -> Option<Self> {
        Self::from_parts(
            option_env!("FANOUT_GOOGLE_CLIENT_ID"),
            option_env!("FANOUT_GOOGLE_CLIENT_SECRET"),
        )
    }

    /// The TikTok client set at build time by `FANOUT_TIKTOK_CLIENT_KEY` and
    /// `FANOUT_TIKTOK_CLIENT_SECRET` (GitHub Actions secrets for the installer build).
    pub fn tiktok_from_build() -> Option<Self> {
        Self::from_parts(
            option_env!("FANOUT_TIKTOK_CLIENT_KEY"),
            option_env!("FANOUT_TIKTOK_CLIENT_SECRET"),
        )
    }
}

/// The folder Tauri installs `externalBin` sidecars into: the executable's own folder.
pub fn bundled_dir_for(exe: &Path) -> Option<PathBuf> {
    exe.parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

impl AppState {
    /// Open the database under `data_dir` and probe the OS keychain.
    pub fn open(data_dir: &Path) -> CoreResult<Self> {
        let db = Db::open(&data_dir.join("fanout.db"))?;
        let secrets = match KeychainSecretStore::open() {
            Ok(store) => Ok(Arc::new(store) as Arc<dyn SecretStore>),
            Err(e) => {
                tracing::error!(error = %e, "OS keychain unavailable; secret storage disabled");
                Err(e.to_string())
            }
        };
        let mut state = Self::with_parts(db, secrets);
        state.bundled_dir = std::env::current_exe().ok().as_deref().and_then(bundled_dir_for);
        state.google_client = BuiltinClient::google_from_build();
        state.tiktok_client = BuiltinClient::tiktok_from_build();
        Ok(state)
    }

    /// State over an explicit database and secret store (tests, tools).
    pub fn with_parts(db: Db, secrets: Result<Arc<dyn SecretStore>, String>) -> Self {
        Self {
            db: Arc::new(Mutex::new(db)),
            secrets,
            http: client(),
            nonces: Arc::new(NonceStore::default()),
            atproto: AtprotoConfig::default(),
            bluesky: Endpoints::default(),
            loopback: LoopbackConfig::default(),
            poll: PollPolicy::default(),
            youtube: YoutubeEndpoints::default(),
            tiktok: TiktokEndpoints::default(),
            connect_cancel: Mutex::new(None),
            path_env: std::env::var_os("PATH"),
            bundled_dir: None,
            google_client: None,
            tiktok_client: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_creates_a_private_database_and_records_keychain_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        let state = AppState::open(dir.path()).expect("open");
        assert!(dir.path().join("fanout.db").exists());
        let db = state.db.lock().expect("lock");
        assert_eq!(db.schema_version().expect("version"), 2);
        // Either outcome is legitimate here; what matters is that a missing
        // keychain is recorded as an error string rather than crashing startup.
        if let Err(reason) = &state.secrets {
            assert!(!reason.is_empty());
        }
        let exe = std::env::current_exe().expect("current exe");
        assert_eq!(state.bundled_dir.as_deref(), exe.parent());
    }

    #[test]
    fn a_built_in_client_needs_both_parts_and_never_prints_its_secret() {
        assert!(BuiltinClient::from_parts(None, Some("GOCSPX-x")).is_none());
        assert!(BuiltinClient::from_parts(Some("id"), None).is_none());
        assert!(BuiltinClient::from_parts(Some("  "), Some("GOCSPX-x")).is_none());
        assert!(BuiltinClient::from_parts(Some("id"), Some(" ")).is_none());
        let c = BuiltinClient::from_parts(Some(" id.apps "), Some(" GOCSPX-x ")).expect("both parts");
        assert_eq!(c.client_id, "id.apps");
        assert_eq!(c.client_secret.expose(), "GOCSPX-x");
        assert!(!format!("{c:?}").contains("GOCSPX"));
        let st = AppState::with_parts(Db::open_in_memory().expect("db"), Err("none".into()));
        assert!(st.google_client.is_none());
        assert!(st.tiktok_client.is_none());
    }

    #[test]
    fn bundled_dir_is_the_executable_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("Fanout.exe");
        assert_eq!(bundled_dir_for(&exe).as_deref(), Some(dir.path()));
    }

    #[test]
    fn bare_executable_name_has_no_bundled_dir() {
        assert_eq!(bundled_dir_for(Path::new("Fanout.exe")), None);
        assert_eq!(bundled_dir_for(Path::new("")), None);
    }
}
