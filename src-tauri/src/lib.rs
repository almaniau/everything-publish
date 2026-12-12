//! Fanout desktop shell: window, IPC commands, and app lifecycle.

pub mod api;
mod commands;
pub mod publishing;
pub mod state;

use fanout_core::logging::subscriber;
use std::path::Path;
use tauri::Manager;

include!("command_list.rs");

fn init_logging(data_dir: &Path, level: &str) {
    let appender = tracing_appender::rolling::daily(data_dir.join("logs"), "fanout.log");
    // Ignore the error if a subscriber is already set (for example a second init in tests).
    let _ = tracing::subscriber::set_global_default(subscriber(appender, level));
}

/// Requeue jobs interrupted by a quit or crash and run every pending job.
fn resume_jobs(state: &state::AppState) {
    let ids = match publishing::resume_jobs(state) {
        Ok(ids) => ids,
        Err(e) => return tracing::error!(error = %e.message, "could not resume publish jobs"),
    };
    if ids.is_empty() {
        return;
    }
    match publishing::runner_ctx(state) {
        Ok(ctx) => commands::spawn_jobs(ctx, ids),
        Err(e) => tracing::warn!(error = %e.message, pending = ids.len(), "pending jobs wait for the keychain"),
    }
}

pub fn run() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            init_logging(&data_dir, "info");
            let state = state::AppState::open(&data_dir)?;
            tracing::info!(version = env!("CARGO_PKG_VERSION"), "fanout started");
            resume_jobs(&state);
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::keychain_status,
            commands::platform_catalog,
            commands::get_settings,
            commands::save_settings,
            commands::list_credentials,
            commands::create_credential,
            commands::set_credential_secret,
            commands::delete_credential,
            commands::list_accounts,
            commands::connect_bluesky,
            commands::connect_youtube,
            commands::connect_tiktok,
            commands::sign_in_setup,
            commands::cancel_connect,
            commands::disconnect_account,
            commands::choose_video,
            commands::list_videos,
            commands::publish_now,
            commands::list_jobs,
            commands::retry_job,
            commands::open_post,
            commands::add_manual_account,
            commands::manual_caption,
            commands::start_manual_post,
            commands::mark_posted,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("fanout failed to start: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::COMMANDS;

    #[test]
    fn every_command_is_allowed_by_the_main_capability() {
        let cap: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).expect("capability json");
        let perms: Vec<&str> = cap["permissions"]
            .as_array()
            .expect("array")
            .iter()
            .filter_map(|p| p.as_str())
            .collect();
        for cmd in COMMANDS {
            let perm = format!("allow-{}", cmd.replace('_', "-"));
            assert!(
                perms.contains(&perm.as_str()),
                "{perm} missing from capabilities/default.json"
            );
        }
        let app_perms = perms.iter().filter(|p| p.starts_with("allow-")).count();
        assert_eq!(
            app_perms,
            COMMANDS.len(),
            "capability allows a command that does not exist"
        );
    }

    #[test]
    fn tiktok_sign_in_commands_are_listed() {
        for cmd in ["connect_tiktok", "sign_in_setup"] {
            assert!(COMMANDS.contains(&cmd), "{cmd} not in COMMANDS");
        }
        assert!(!COMMANDS.contains(&"youtube_setup"), "replaced by sign_in_setup");
    }

    #[test]
    fn handler_registers_every_listed_command() {
        let src = include_str!("lib.rs");
        for cmd in COMMANDS {
            assert!(
                src.contains(&format!("commands::{cmd},")),
                "{cmd} not in generate_handler!"
            );
        }
    }
}
