//! Windows packaging guarantees: the installer carries ffmpeg/ffprobe where the
//! app looks for them, installs per user, ships the FFmpeg license, and the
//! FFmpeg download is pinned and checksum-verified (fail closed).

use std::path::{Path, PathBuf};

use fanout_core::media::locate::Tool;
use serde_json::Value;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn windows_config() -> Value {
    serde_json::from_str(&read("src-tauri/tauri.windows.conf.json")).expect("valid JSON")
}

fn has_sha256(s: &str) -> bool {
    s.split(|c: char| !c.is_ascii_hexdigit()).any(|w| w.len() == 64)
}

#[test]
fn windows_config_builds_a_per_user_nsis_installer() {
    let c = windows_config();
    assert_eq!(c["bundle"]["targets"], serde_json::json!(["nsis"]));
    assert_eq!(c["bundle"]["windows"]["nsis"]["installMode"], "currentUser");
}

#[test]
fn windows_config_bundles_the_sidecars_the_locator_looks_for() {
    let c = windows_config();
    let bins: Vec<&str> = c["bundle"]["externalBin"]
        .as_array()
        .expect("externalBin array")
        .iter()
        .map(|v| v.as_str().expect("string"))
        .collect();
    let expected: Vec<String> = [Tool::Ffmpeg, Tool::Ffprobe]
        .iter()
        .map(|t| {
            let name = t.file_name();
            let stem = name.strip_suffix(std::env::consts::EXE_SUFFIX).unwrap_or(&name);
            format!("binaries/{stem}")
        })
        .collect();
    assert_eq!(bins, expected);
}

#[test]
fn windows_installer_ships_the_ffmpeg_license_and_source_offer() {
    let c = windows_config();
    let res = c["bundle"]["resources"].as_object().expect("resources map");
    for file in ["binaries/FFMPEG-LICENSE.txt", "binaries/FFMPEG-SOURCE.txt"] {
        assert!(res.contains_key(file), "missing resource {file}");
    }
}

#[test]
fn ffmpeg_download_is_pinned_and_checksum_verified() {
    let script = read("scripts/fetch-ffmpeg-windows.sh");
    assert!(script.contains("set -euo pipefail"));
    assert!(script.contains("https://github.com/GyanD/codexffmpeg/releases/download/"));
    assert!(has_sha256(&script), "no pinned 64-hex SHA-256 in the script");
    assert!(script.contains("sha256sum -c"), "checksum is not verified");
}

#[test]
fn sidecar_binaries_are_never_committed() {
    assert!(read(".gitignore").lines().any(|l| l.trim() == "/src-tauri/binaries/"));
}
