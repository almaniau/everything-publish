# Progress and handoff

Last updated: 2026-12-10, end of Phase 1. Written before a planned `/compact`
(strategic-compact skill): everything needed to continue is in this file,
`docs/PLAN.md`, and `CLAUDE.md`.

## Decisions in force

- Plan approved with the PLAN.md section 13 defaults: GPL-3.0-or-later; X is
  Assisted Manual only; Bluesky uses OAuth with app password as opt-in; TikTok
  defaults to inbox drafts; Instagram assumed Business/Creator linked to a Page.
- Shell: Tauri 2 + Rust core + React/TS. Core crate has no Tauri dependency.
- Phase 0 live verification is **not done**: it needs the user's developer
  accounts (checklist: `docs/verification-2026-12.md`). Platform facts in
  `catalog.rs` are the 2026-12-10 research values.

## Done

| Area | State |
|---|---|
| Phase 0 scaffold | Workspace, lint, fmt, clippy (`-D warnings`), CI matrix (`.github/workflows/ci.yml`), `deny.toml`, icons |
| Core (`crates/fanout-core`) | `db` (WAL, FK, 0600 file, migration 0001 full schema), `secrets` (keyring v4, fail closed, 2,560-byte cap), `credentials`, `accounts`, `settings`, `catalog`, `redact`, `logging`. 70 unit tests + 1 real-keychain integration test. Coverage 97.3% lines with keychain test |
| App (`src-tauri`) | `api` (testable command logic, error mapping hides internals), `state`, `commands`, app-manifest permission allowlist. 15 tests, 97.2% lines (glue excluded) |
| UI (`ui`) | `lib/ipc.ts` (strict zod schemas), Settings page: keychain banner, settings form, developer-credentials panel. 35 tests, 98.5% lines, 90.5% branches |
| Smoke | Production-mode binary launched under Xvfb with a test keyring; settings page rendered through permission-gated IPC with the real CSP |

## Environment notes (non-obvious)

- `keyring` is v4 (default `v1` feature = native stores). No mock fallback exists; `Entry::store_status()` reports init failure.
- `rusqlite` pinned to 0.43 to match `rusqlite_migration` 2.9 (single `libsqlite3-sys`).
- Headless Linux keychain: a fresh gnome-keyring has no `login` collection and prompts to create one. `scripts/with-linux-keyring.sh` pre-creates a plaintext test keyring in a temp `XDG_DATA_HOME`.
- With an app manifest in `build.rs`, every command needs an `allow-<cmd>` entry in `capabilities/default.json`; a unit test enforces that.
- `tauri::generate_context!` needs `dist/` to exist: run `npm run build` (or create `dist/index.html`) before `cargo build`.

## Not done / open

- No git commit yet (user has not asked). No remote repository exists; the container is ephemeral.
- `cargo deny check licenses bans`: passes locally (only duplicate-version warnings from Tauri transitive deps). Advisories check runs in CI.
- UI E2E (tauri-driver) not set up yet; planned with the stub platform in Phase 3.

## Next: Phase 2 (Bluesky end to end)

Files per PLAN.md section 9: `oauth/{pkce,state,loopback,browser,dpop,atproto}.rs`,
`media/{locate,probe}.rs`, `adapters/bluesky/*`, `commands/{accounts,videos,jobs}`,
UI Accounts, Compose, and Dashboard. Start with failing tests for loopback hardening
(wrong Host, wrong state, replay, timeout) and PKCE vectors (RFC 7636 appendix B).
Evaluate the `atrium-oauth` crate before writing DPoP by hand.
