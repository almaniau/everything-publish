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
];
