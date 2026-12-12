# Progress and handoff

Last updated: 2026-12-12, Phase 5 TikTok (branch `phase-5-tiktok` on top of
`phase-4-simple-youtube` on top of `phase-4-instagram` on top of `phase-4-meta` on top of
`phase-3-youtube`; none merged).
Everything needed to continue is in this file, `docs/PLAN.md` (section 9 "Roadmap rework" is the
current order), `CLAUDE.md`, and `docs/tdd/phase-*.tdd.md`.

## Decisions in force

- Plan approved with the PLAN.md section 13 defaults: GPL-3.0-or-later; X is
  Assisted Manual only; Bluesky uses OAuth with app password as opt-in; TikTok
  defaults to inbox drafts. (The Instagram Business/Creator assumption was dropped 2026-12-12.)
- Shell: Tauri 2 + Rust core + React/TS. Core crate has no Tauri dependency.
- 2026-12-11: the user dropped an iPhone version and chose **Windows-first**: the Windows
  installer is the release target; macOS and Linux code and CI stay, packaging for them waits
  for Phase 10. Testing is by downloading the unsigned installer artifact from GitHub Actions.
- 2026-12-11 roadmap rework: short-form platforms first. Order: 3 YouTube, 4 Meta (IG Reels +
  FB Page), 5 TikTok, 6 media pipeline, 7 more platforms (LinkedIn, Mastodon; X, Snapchat,
  Threads, Pinterest as Assisted Manual), 8 scheduling, 9 packaging. Bluesky stays. The user's
  Instagram is or will be Business/Creator linked to a Page.
- Platforms get typed connect commands (`connect_bluesky(handle)`, `connect_youtube(credential_id)`),
  not one generic command. Manual platforms use `add_manual_account(platform, handle)`.
- 2026-12-12, at the user's request ("make this simpler to set up by removing Facebook ... not
  mess with Instagram settings"): **Facebook Page dropped** and **Instagram is Assisted Manual**.
  Reason: every Instagram API path needs a Business/Creator account, and the only one without a
  Page (Instagram Login) needs a public `video_url` (no local upload), which breaks no-cloud.
  The automatic Meta code (Graph v26.0, `localhost:53682` redirect, rupload) stays on branch
  `phase-4-meta`. `PlatformId::FacebookPage` remains so DB CHECK constraints parse, but
  `is_offered()` is false: not in the catalog, refused by credentials and accounts.
- Assisted Manual flow: a manual job stays `pending` (runner and resume skip it). Dashboard
  `manual_caption` -> clipboard -> `start_manual_post` (opens instagram.com, reveals the file);
  `mark_posted` does pending -> processing -> `limited`, error_code `manual`, URL = pasted
  `/reel/` or `/p/` link on www.instagram.com, else the profile.
- 2026-12-12: Fanout has **one user, who may not be technical**. YouTube gets a **built-in
  Google desktop client** compiled in from `FANOUT_GOOGLE_CLIENT_ID` / `FANOUT_GOOGLE_CLIENT_SECRET`
  (GitHub Actions secrets in `windows-installer.yml`; `option_env!` in `src-tauri/src/state.rs`).
  This relaxes the original "bring your own credentials" rule for YouTube only; Google treats
  installed-app secrets as non-confidential. Order: client chosen > own client in Settings >
  built-in (saved once, secret in the keychain). Without the secrets the app behaves as before.
- 2026-12-12, Phase 5: **TikTok is drafts only** (inbox upload, `video.upload` scope). No Direct
  Post: unaudited it is private-only and needs a private account. Jobs end `limited` /
  `draft_inbox`; the Dashboard shows "Draft in your TikTok app" and **Copy caption** (the inbox
  upload carries no caption). TikTok also gets a **built-in client** from
  `FANOUT_TIKTOK_CLIENT_KEY` / `FANOUT_TIKTOK_CLIENT_SECRET`, same order as YouTube.
  `sign_in_setup -> {youtube, tiktok}` replaced `youtube_setup`; `client_for(platform)` replaced
  `youtube_client`. OAuth `Dialect::Tiktok`: `client_key`, comma scopes, hex PKCE, errors in a
  200 body, revoke with key and secret.
- 2026-12-12: Shorts need no extra option. The user's friend mainly uploads Shorts, filmed
  vertically; YouTube makes vertical or square videos of 3 minutes or less Shorts on its own and
  Compose already says which one an upload becomes. The user confirmed **vertical-only is fine**:
  no crop-to-vertical conversion.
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
| Phase 2 core | `oauth/{pkce,state,loopback,browser,dpop,http,atproto}`, `media/{locate,probe}`, `adapters/bluesky/{post,api,publish,auth}`, `videos`, `jobs`, `runner`, migration 0002 (`auth_meta_json`) |
| Phase 2 app | `publishing.rs` (testable command logic), 10 new commands, opener and dialog plugins (Rust-side only), job resume on launch |
| Phase 2 UI | Compose (grapheme counter), Dashboard (polling, retry, open post), Accounts (connect, cancel, disconnect), nav |
| Phase 2W (Windows) | `media::process::quiet_command` (CREATE_NO_WINDOW), `dunce` paths, bundled-FFmpeg folder = exe folder, keychain stores raw UTF-8 bytes (Windows UTF-16 bug fixed), pinned FFmpeg 9.1 GPL sidecars (`scripts/fetch-ffmpeg-windows.sh`), `tauri.windows.conf.json` (NSIS, per user), `windows-installer.yml` with installed-app smoke test, GPL `LICENSE`, `docs/INSTALL-windows.md`. CI green on windows-2022, ubuntu-24.04, macos-latest. Installer 61 MB. Evidence: `docs/tdd/phase-2w-windows.tdd.md` |
| Phase 3 (YouTube) | `oauth/oauth2.rs` (generic auth code + PKCE, loopback, refresh, revoke), `adapters/registry.rs`, `adapters/youtube/{mod,auth,metadata,upload}.rs` (resumable upload, session pinned to Google's host, Shorts check, quota and reauth mapping), `jobs::mark_limited`, runner dispatch by platform, `connect_youtube` command, Accounts cards per platform, Compose YouTube section, Dashboard limited state, `docs/setup/youtube.md`. 291 Rust tests, 94.92% lines; 78 UI tests, 99.38% lines. Evidence: `docs/tdd/phase-3-youtube.tdd.md` |
| Phase 4 (Meta, superseded; on branch `phase-4-meta` only) | `oauth::loopback::LoopbackHost` (localhost redirects), `oauth2::Provider` fixed port and host plus Meta error objects, `adapters/meta/{mod,auth,instagram,facebook}.rs` (Connect Meta, IG Reels resumable upload with publish-limit check and crash reconciliation, FB Page Reel or Page video), registry and runner dispatch, `connect_meta` command, Accounts Meta card, Compose Instagram counters and share to feed, Facebook Reel hint, Settings Meta label, `docs/setup/meta.md`. 340 Rust tests, 95.13% lines; 90 UI tests, 99.45% lines. Evidence: `docs/tdd/phase-4-meta.tdd.md` |
| Phase 4 rework (Instagram assisted) | Meta API code removed (`adapters/meta`, `connect_meta`, share to feed, Facebook UI). `adapters/instagram.rs` (Reels limits, username and post-link checks), `accounts::add_manual`, `jobs::mark_posted`, `registry::is_manual`, runner skips manual jobs, commands `add_manual_account`, `manual_caption`, `start_manual_post`, `mark_posted`, Accounts username form, Dashboard Post on Instagram and Mark as posted, `docs/setup/instagram.md`. 319 Rust tests, 94.89% lines; 90 UI tests, 98.99% lines. Evidence: `docs/tdd/phase-4-instagram.tdd.md` |
| One-click YouTube | `BuiltinClient` (build-time env), `publishing::{youtube_client, youtube_setup}`, `connect_youtube(Option<Uuid>)`, command `youtube_setup`, Accounts one-click card with Google warning steps, workflow env, `docs/setup/youtube.md` Part A (builder, once) / Part B (user). App 50 tests; UI 92 tests, 99% lines. Evidence: `docs/tdd/phase-4-simple-youtube.tdd.md` |
| Phase 5 (TikTok) | `oauth2::Dialect`, `adapters/tiktok/{mod,auth,metadata,upload}.rs` (Login Kit desktop, chunked `FILE_UPLOAD` to the inbox, `publish_id` checkpoint so a finished upload resumes with a status check only, upload host pinned to `*.tiktokapis.com`, pending-draft limit, reauth and rate-limit mapping), registry and runner (`attempt_tiktok`, `limited/draft_inbox`), app `client_for`, `connect_tiktok`, `sign_in_setup`, `caption`, TikTok disconnect, workflow env, Accounts TikTok card, Compose draft note and 2,200 counter, Dashboard draft row and Copy caption, `docs/setup/tiktok.md`, privacy policy TikTok section. Core 291, app 59 tests, 95.65% lines; UI 99 tests, 98.82% lines. Evidence: `docs/tdd/phase-5-tiktok.tdd.md` |
| Phase 2 checks | 237 Rust tests, 95.19% lines; 63 UI tests, 99.27% lines / 91.12% branches; smoke launch OK. Evidence: `docs/tdd/phase-2-bluesky.tdd.md` |

## Environment notes (non-obvious)

- `keyring` is v4 (default `v1` feature = native stores). No mock fallback exists; `Entry::store_status()` reports init failure.
- `rusqlite` pinned to 0.43 to match `rusqlite_migration` 2.9 (single `libsqlite3-sys`).
- Headless Linux keychain: a fresh gnome-keyring has no `login` collection and prompts to create one. `scripts/with-linux-keyring.sh` pre-creates a plaintext test keyring in a temp `XDG_DATA_HOME`.
- With an app manifest in `build.rs`, every command needs an `allow-<cmd>` entry in `capabilities/default.json`; a unit test enforces that.
- `tauri::generate_context!` needs `dist/` to exist: run `npm run build` (or create `dist/index.html`) before `cargo build`.
- `FANOUT_FFMPEG_TEST=1` enables tests that run real ffmpeg/ffprobe (CI Linux sets it).
- atproto OAuth is hand-written (`atrium-oauth` rejected: pre-1.0, native-tls, store adapters). `reqwest` 0.12 + rustls; 0.13 defaults to aws-lc-rs.
- p256 0.14 / ecdsa 0.17 API: `to_sec1_point(false)`, `SigningKey::from_slice`.
- Async Tauri commands must not hold a `MutexGuard` across `.await`; bind guards in blocks.
- Windows builds need `scripts/fetch-ffmpeg-windows.sh` first: tauri-build fails if the `externalBin` sidecars are missing. Linux/macOS builds ignore `tauri.windows.conf.json`.
- keyring's Windows store widens `set_password` to UTF-16 (halving the 2,560-byte blob); `KeychainSecretStore` uses `set_secret`/`get_secret` with UTF-8 bytes.
- GitHub retired the `macos-14` image; CI uses `macos-latest`. Windows `taiki-e/install-action` logs a "bash startup failure" warning but retries successfully.
- Fetching GitHub release metadata via the API is blocked from this container for unattached repos; release downloads (github.com -> release-assets) work.

## Not done / open

- Repo: `almaniau/everything-publish` (public; the user can make it private in GitHub settings). Phase 2 is on branch `phase-2-bluesky`; no PR opened.
- No live Bluesky run yet (see Known gaps in the evidence report): verify `transition:generic` allows `getServiceAuth` for video upload, and the 409 `already_exists` body.
- Not done: app password opt-in, `getUploadLimits` pre-check, runner concurrency cap (`max_upload_concurrency`).
- `cargo deny check licenses bans`: passes locally (only duplicate-version warnings from Tauri transitive deps). Advisories check runs in CI.
- UI E2E (tauri-driver) not set up yet; planned with the stub platform in Phase 3.

## Next

1. The builder does `docs/setup/youtube.md` Part A (Google project, Desktop client, two GitHub
   secrets) and re-runs **windows-installer** on `phase-4-simple-youtube`. Then the user clicks
   Connect YouTube (Part B).
2. The user installs the installer from the latest green **windows-installer** run on
   `phase-4-simple-youtube` (`docs/INSTALL-windows.md`), adds their Instagram username, publishes,
   clicks Post on Instagram, shares on instagram.com, and clicks Mark as posted
   (`docs/setup/instagram.md`). Record any instagram.com size or length refusal in
   `docs/verification-2026-12.md` row 9.
3. Still pending from Phase 3: the live YouTube run (Short or not; Public kept private or not)
   and the live Bluesky run.
4. TikTok: the builder does `docs/setup/tiktok.md` Part A (developer app, Login Kit Desktop
   redirect `http://127.0.0.1:*/callback`, Content Posting API with Direct Post off, sandbox
   target user, two GitHub secrets) and re-runs **windows-installer** on `phase-5-tiktok`. Then
   the user clicks Connect TikTok and publishes one video. Record verification rows 5 and 6
   (inbox upload from a sandbox app; desktop redirect and hex PKCE accepted). If the sandbox
   refuses inbox upload, submit the app for review.
5. Phase 6: media pipeline (PLAN.md section 9).
