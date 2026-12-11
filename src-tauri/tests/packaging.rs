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
    let text = read("src-tauri/tauri.windows.conf.json");
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("tauri.windows.conf.json: {e}"))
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

#[test]
fn ci_runs_real_ffmpeg_tests_on_windows_and_uses_live_runner_images() {
    let ci = read(".github/workflows/ci.yml");
    assert!(
        ci.contains("scripts/fetch-ffmpeg-windows.sh"),
        "Windows job does not fetch FFmpeg"
    );
    assert!(ci.contains("runner.os == 'Windows'"));
    assert!(
        ci.matches("FANOUT_FFMPEG_TEST=1").count() >= 2,
        "Windows does not run real-ffmpeg tests"
    );
    assert!(!ci.contains("macos-14"), "macos-14 runner images are retired");
}

#[test]
fn installer_workflow_builds_smoke_tests_then_uploads() {
    let wf = read(".github/workflows/windows-installer.yml");
    let build = wf.find("tauri build").expect("builds with the Tauri CLI");
    let smoke = wf
        .find("scripts/windows-smoke.ps1")
        .expect("runs the installed-app smoke test");
    let upload = wf.find("actions/upload-artifact").expect("uploads the installer");
    assert!(build < smoke && smoke < upload, "order must be build, smoke, upload");
    assert!(wf.contains("windows-2022"));
    assert!(wf.contains("bundle/nsis/"));
    assert!(wf.contains("workflow_dispatch"));
}

#[test]
fn smoke_test_checks_install_sidecars_launch_data_and_uninstall() {
    let ps = read("scripts/windows-smoke.ps1");
    for needle in [
        "'/S'",
        "ffprobe.exe",
        "ffmpeg.exe",
        "HasExited",
        "app.fanout.desktop",
        "fanout.db",
        "fanout.log",
        "panicked",
        "keychain unavailable",
        "uninstall.exe",
    ] {
        assert!(ps.contains(needle), "smoke script does not check {needle}");
    }
}

#[test]
fn installer_ships_fanouts_own_gpl3_license() {
    let license = read("LICENSE");
    assert!(license.contains("GNU GENERAL PUBLIC LICENSE"));
    assert!(license.contains("Version 3, 29 June 2007"));
    let c = windows_config();
    assert_eq!(c["bundle"]["resources"]["../LICENSE"], "licenses/FANOUT-LICENSE.txt");
}
