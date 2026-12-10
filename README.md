# Fanout

Local, free, multi-platform video publishing desktop app. Drop in one video and
publish it to every connected platform from your own computer: no backend, no
hosted database, no subscriptions. See [docs/PLAN.md](docs/PLAN.md).

**Status:** Phase 1 (core shell, SQLite, OS keychain, settings, log redaction).
No platform can publish yet.

## Layout

| Path | What |
|---|---|
| `crates/fanout-core` | Rust core with no UI dependency: SQLite schema and repositories, keychain secret store, settings, platform catalog, log redaction |
| `src-tauri` | Tauri 2 shell: IPC commands (permission-gated), app state, logging |
| `ui` | React + TypeScript UI, all IPC responses validated with zod |
| `scripts/with-linux-keyring.sh` | Runs a command with a throwaway gnome-keyring (headless Linux tests) |
| `docs/verification-2026-12.md` | Phase 0 checklist of platform claims to verify with real accounts |

## Develop

Prerequisites: Rust stable, Node 22, and on Linux the Tauri system libraries
(`libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`).

```bash
npm ci
```

```bash
npm run tauri dev
```

## Test

```bash
npm run coverage
```

```bash
cargo test --workspace
```

Real keychain tests are opt-in because they touch the OS keychain:

```bash
FANOUT_KEYCHAIN_TEST=available cargo test -p fanout-core --test keychain
```

On headless Linux, wrap it: `scripts/with-linux-keyring.sh <command>`.

## Security model (Phase 1)

- Tokens and client secrets live only in the OS keychain. If the keychain is unavailable, the app refuses to store secrets; there is no file fallback.
- SQLite holds no secrets; a test fails the build if a column could hold one.
- Every log line is redacted (bearer tokens, OAuth parameters, credential headers and JSON fields).
- The UI can call only the commands listed in `src-tauri/capabilities/default.json`; responses with unexpected fields are rejected.

## License

GPL-3.0-or-later. MIT-licensed files vendored from ECC (affaan-m/ECC, commit 4adeee6): `.claude/skills/strategic-compact` (see `.claude/skills/ECC-LICENSE.txt`) and a minimal `ecc` plugin in `tools/ecc-plugin` providing `/ecc:plan` and `/ecc:tdd-workflow`, enabled through `.claude/settings.json`. No ECC hooks, agents, or scripts are included.
