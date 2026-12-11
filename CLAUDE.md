# Fanout

Local multi-platform video publisher. Plan: `docs/PLAN.md`. Current state and next step: `docs/PROGRESS.md` (read it first).

## Rules
- TDD: failing test first, then implement, then refactor. Coverage gate 80% (Rust: `cargo llvm-cov`; UI: `npm run coverage`).
- Secrets only in the OS keychain via `fanout_core::secrets::SecretStore`. Never in SQLite, files, logs, or IPC responses. Fail closed.
- Command logic goes in `src-tauri/src/api.rs` or `publishing.rs` (testable); `commands.rs` stays thin. New command: add to `command_list.rs`, `generate_handler!`, and `capabilities/default.json`.
- UI parses every IPC response with a strict zod schema. No inline styles (CSP).
- Compact only at phase boundaries, after updating `docs/PROGRESS.md` (`.claude/skills/strategic-compact`).

## Commands
- `npm run build` then `cargo test --workspace`
- `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all`
- `npm run coverage`, `npm run lint`, `npm run typecheck`
- Real ffmpeg tests: `FANOUT_FFMPEG_TEST=1 cargo test --workspace`
- Windows: run `scripts/fetch-ffmpeg-windows.sh` before any build (tauri-build needs the sidecars). Windows-only behavior gets `#[cfg(windows)]` tests that run on the windows-2022 CI job; cross-lint from Linux with `cargo clippy --target x86_64-pc-windows-gnu -p fanout-core --all-targets -- -D warnings`. Launch helper tools only through `media::process::quiet_command`.
- Real keychain test on headless Linux: `FANOUT_KEYCHAIN_TEST=available scripts/with-linux-keyring.sh cargo test -p fanout-core --test keychain`

## ECC
`/ecc:plan` and `/ecc:tdd-workflow` come from the local plugin in `tools/ecc-plugin` (enabled in `.claude/settings.json`). Plan with `/ecc:plan`, implement each phase with `/ecc:tdd-workflow`.
