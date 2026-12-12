// Shared by build.rs (permission manifest) and lib.rs (tests). Every app
// command must be listed: with an app manifest, Tauri denies any command a
// capability does not explicitly allow.
pub const COMMANDS: &[&str] = &[
    "keychain_status",
    "platform_catalog",
    "get_settings",
    "save_settings",
    "list_credentials",
    "create_credential",
    "set_credential_secret",
    "delete_credential",
    "list_accounts",
    "connect_bluesky",
    "connect_youtube",
    "youtube_setup",
    "cancel_connect",
    "disconnect_account",
    "choose_video",
    "list_videos",
    "publish_now",
    "list_jobs",
    "retry_job",
    "open_post",
    "add_manual_account",
    "manual_caption",
    "start_manual_post",
    "mark_posted",
];
