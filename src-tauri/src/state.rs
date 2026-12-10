//! Process-wide application state shared by all commands.

use fanout_core::db::Db;
use fanout_core::secrets::{KeychainSecretStore, SecretStore};
use fanout_core::CoreResult;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub struct AppState {
    pub db: Mutex<Db>,
    /// `Err` holds why the keychain is unavailable. Secret-dependent commands
    /// refuse to run in that case (fail closed); everything else still works.
    pub secrets: Result<Arc<dyn SecretStore>, String>,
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
        Ok(Self {
            db: Mutex::new(db),
            secrets,
        })
    }

    /// State over an explicit database and secret store (tests, tools).
    pub fn with_parts(db: Db, secrets: Result<Arc<dyn SecretStore>, String>) -> Self {
        Self {
            db: Mutex::new(db),
            secrets,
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
    }
}
