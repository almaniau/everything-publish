# Phase 2W: Windows build and installer, TDD evidence

- **Branch:** `phase-2w-windows`, cut from `phase-2-bluesky` (b27f888).
- **Source plan:** "Phase 2W: Fanout on Windows", approved 2026-12-11. The user chose Windows-first: the Mac and Linux code stays, with no packaging work for them now. Testing is by downloading the unsigned installer built by GitHub Actions.
- **Scope:** the Phase 2 features, made to work and ship on Windows. No new product features.

## User journeys

1. As a Windows user, I want to download one installer and run it without admin rights, so that I can use Fanout without installing developer tools.
2. As a Windows user without FFmpeg, I want to add a video and have it read correctly, so that I don't have to install FFmpeg myself.
3. As a Windows user, I want sign-in tokens saved in Credential Manager whatever their length, up to the documented 2,560-byte cap, so that connecting an account doesn't fail.
4. As a Windows user, I want no console windows flashing while Fanout reads videos, and no `\\?\` prefixes on file paths.
5. As the maintainer, I want every push tested on Windows and an installer produced only after it passes an install, launch, and uninstall check.

## RED and GREEN record

| Slice | RED commit | RED evidence | GREEN commit | GREEN evidence |
|---|---|---|---|---|
| A: core Windows correctness | 9d6aef3 | Linux `cargo test --workspace --no-fail-fast`: 4 failed on `todo!()`. Windows CI run 48686383663: the 3 app tests failed the same way; cargo stopped before the core crate. | 746677b | Linux: app 29 and core 210 passed. Windows CI run 48689789471: `child_has_no_console_window`, `validated_paths_have_no_verbatim_prefix`, and `runs_the_program_and_captures_output` passed. |
| B: bundled FFmpeg and NSIS config | 3feb319 | `cargo test -p fanout-app --test packaging`: 0 passed, 5 failed. | f303242 | 5 passed. A tampered download is rejected: exit 1, archive deleted. |
| C: CI, installer workflow, smoke test | 7b73a49 | packaging: 5 passed, 3 failed. | e073eb9 | 8 passed. Installer runs 48688007124 and 48689789480: `SMOKE PASS`. |
| License shipped | 0acbeb2 | packaging: 8 passed, 1 failed (no `LICENSE`). | bea3383 | 9 passed. |
| Keychain on Windows (found by CI) | 8bf3320 | Windows CI run 48688006682: `real_keychain_round_trip_or_fail_closed` failed with "Value of 'password encoded as UTF-16' is longer than the platform limit of 2560 chars". `source_path_validation` still expected the `\\?\` form. | 526a7e3 | Windows CI run 48689789471: the keychain round trip at the full 2,560 bytes passed, and `source_path_validation` passed. On Linux the real keychain test passed through `scripts/with-linux-keyring.sh`. |

Supporting commits:
- 06b1ed8: CI runs on every branch push.
- fb47d3a: CI uses `--no-fail-fast`.
- ef40e8f: docs.

## What the tests guarantee

| # | Guarantee | Test | Type | Result |
|---|---|---|---|---|
| 1 | Helper tools launched by Fanout get no console window on Windows | `media::process::tests::child_has_no_console_window` (`cfg(windows)`) | integration | PASS on windows-2022 |
| 2 | `quiet_command` still runs the program and captures its output | `media::process::tests::runs_the_program_and_captures_output` | integration | PASS on Linux, macOS, and Windows |
| 3 | Validated video paths have no `\\?\` prefix and keep the drive letter | `media::probe::tests::validated_paths_have_no_verbatim_prefix` | unit | PASS on windows-2022 |
| 4 | The bundled-FFmpeg folder is the executable's folder; a bare name gives none | `state::tests::bundled_dir_*` | unit | PASS |
| 5 | `AppState::open` sets the bundled folder from the real executable | `state::tests::open_creates_a_private_database_and_records_keychain_state` | integration | PASS |
| 6 | Credential Manager stores and returns a secret of exactly `MAX_SECRET_BYTES` and rejects one byte more | `tests/keychain.rs` (`FANOUT_KEYCHAIN_TEST=available`) | integration, real keychain | PASS on Windows, macOS, and Linux |
| 7 | Windows builds produce a per-user NSIS installer | `packaging::windows_config_builds_a_per_user_nsis_installer` | config | PASS |
| 8 | The bundled sidecars are the exact names the locator looks for | `packaging::windows_config_bundles_the_sidecars_the_locator_looks_for` | config | PASS |
| 9 | The installer ships the FFmpeg license, build configuration, and source offer, plus Fanout's GPL-3.0 license | `packaging::windows_installer_ships_*`, `installer_ships_fanouts_own_gpl3_license` | config | PASS |
| 10 | The FFmpeg download is pinned to a SHA-256, verified, and fails closed | `packaging::ffmpeg_download_is_pinned_and_checksum_verified` plus a manual tamper run | config and script | PASS |
| 11 | FFmpeg binaries are never committed | `packaging::sidecar_binaries_are_never_committed` | config | PASS |
| 12 | Windows CI runs the real-FFmpeg tests; no retired runner images | `packaging::ci_runs_real_ffmpeg_tests_on_windows_and_uses_live_runner_images` | config | PASS |
| 13 | The installer is uploaded only after it builds and passes the smoke test | `packaging::installer_workflow_builds_smoke_tests_then_uploads` | config | PASS |
| 14 | The installed app installs silently, has its sidecars next to it, stays running, creates its database and log, shows no panic, has a working keychain, and uninstalls | `scripts/windows-smoke.ps1` in `windows-installer.yml` | E2E (installed app) | PASS, runs 48688007124 and 48689789480 |
| 15 | Real FFmpeg 9.1 reads a generated clip through the bundled build on Windows | `publishing::tests::add_video_probes_real_files` with `FANOUT_FFMPEG_TEST=1` | integration | PASS on windows-2022 |

## Final validation

- **Linux, local:**
  - Command: `FANOUT_FFMPEG_TEST=1 FANOUT_KEYCHAIN_TEST=available scripts/with-linux-keyring.sh cargo llvm-cov --workspace --no-fail-fast --fail-under-lines 80`.
  - Results: 249 tests passed (app lib 29, packaging 9, core 210, keychain 1).
  - Coverage: lines 97.60%, regions 95.50%.
- **Lint and format:**
  - `cargo clippy --workspace --all-targets -- -D warnings` is clean.
  - `cargo clippy --target x86_64-pc-windows-gnu -p fanout-core --all-targets -- -D warnings` is clean.
  - `cargo fmt --check` is clean.
- **UI:** `npm run coverage` gives 63 tests passing, 99.27% lines and 91.12% branches. Typecheck and lint are clean. The UI did not change.
- **CI run 48689789471:** all jobs green (ui, ubuntu-24.04, macos-latest, and windows-2022).
  - The Windows job ran with real FFmpeg and real Credential Manager.
  - Windows coverage: lines 95.48%.
- **Installer run 48689789480:** green. Artifact `fanout-windows-installer` holds `Fanout_0.1.0_x64-setup.exe`, 61 MB, kept until 2026-12-25.

## Known gaps

- **No Windows RED for the console flag:** `child_has_no_console_window` never ran on Windows without the fix. On the RED run cargo stopped at the app crate before reaching it, so the test shows the fixed behavior but not the failure before. It relies on `GetConsoleWindow` returning 0 under `CREATE_NO_WINDOW`.
- **Installed name:** the executable installs as `fanout-app.exe` (Cargo's binary name). The Start menu entry is "Fanout". Renaming it with `mainBinaryName` is cosmetic and deferred.
- **Unsigned installer:** SmartScreen warns. Free signing through SignPath Foundation stays in Phase 10.
- **Unused binary:** `ffmpeg.exe` ships but isn't used until Phase 5 (render). Shipping both keeps the installer at 61 MB, under the 120 MB threshold in the plan.
- **Source offer:** `FFMPEG-SOURCE.txt` links the upstream commit and makes a three-year written offer. This is not a legal review.
- **Still pending from Phase 2:** the live Bluesky run on the user's Windows PC, which is now possible with the downloadable installer. UI WebDriver E2E stays in Phase 3.
