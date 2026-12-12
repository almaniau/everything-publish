# Fanout: Local Multi-Platform Video Publisher (Plan v1)

Status: **PLAN ONLY. Awaiting approval. No implementation code has been written.**
Date: 2026-12-10. Codename "Fanout" is a placeholder.

Confidence legend used throughout: **[C]** certain (stable, well-documented behavior), **[L]** likely (multiple consistent 2026 sources, not checked against the vendor's primary page), **[S]** speculating or sources conflict (verify in Phase 0 spike before building on it).

Research caveat: this environment's network policy blocked direct fetches of developers.google.com, developers.tiktok.com, developers.facebook.com, docs.x.com, and developer.x.com. Findings come from web search over vendor docs, vendor changelogs, and third-party 2026 guides. Every [L] and [S] item has a verification task in Phase 0.

---

## 1. Bottom line

1. **Shell: Tauri 2 with a Rust core** and a React + TypeScript UI. Rust owns all networking, tokens, ffmpeg, SQLite, and the queue; the WebView never sees a token.
2. **Free and fully automatable (a):** Bluesky, Mastodon, YouTube, Facebook Pages (own Page, dev mode).
3. **Free with limitations (b):** Instagram Reels (Professional account linked to a Page, 50 posts/24h), TikTok (unaudited apps: private-only direct post or draft-to-inbox), LinkedIn (personal profile only, re-auth every 60 days).
4. **Not feasible free (c):** X. Free tier closed to new developers Feb 2026; posting is pay-per-use. Replace with an "Assisted Manual" mode.
5. **Browser automation (Playwright on the user's logged-in session): exclude.** ToS violations, real ban risk on the user's own accounts, and weekly breakage. Assisted Manual covers the gap safely.
6. **Biggest architectural surprise:** RFC 8252 random-port loopback is only honored by Google, TikTok (wildcard port), and AT Protocol. Meta, LinkedIn, and Mastodon need an exact pre-registered redirect URI, so the OAuth module supports both random-port and fixed-port modes per platform.
7. **One architecture-changing question for you:** open-source (GPL) or closed-source license. It decides how ffmpeg is shipped and whether free Windows code signing is available. See Section 13.

---

## 2. Requirements (restated)

**Functional**
- R1. Connect accounts per platform using bring-your-own developer credentials (client ID, optional secret) entered in Settings, guided by an in-app per-platform setup wizard.
- R2. Drop in one video; enter title, description, hashtags, and thumbnail; set per-platform overrides.
- R3. Validate the video and metadata against each platform's limits before publishing; produce compliant per-platform renditions via local ffmpeg.
- R4. Publish now or schedule. One independent job per (video, platform account). Per-job status, progress, and retry of only the failed platforms.
- R5. Scheduling runs only while the app is running; missed jobs are handled on launch; optional tray/background and launch-at-login.

**Non-functional / hard constraints**
- N1. Local only: no backend, no hosted DB, no cloud relay. SQLite plus local filesystem.
- N2. Zero recurring cost for every API, library, and tool.
- N3. OAuth 2.0 authorization code with PKCE over a loopback redirect bound to 127.0.0.1; system browser, never an embedded WebView.
- N4. Tokens and client secrets only in the OS keychain; never in SQLite, files, or logs.
- N5. Single user, single machine.
- N6. TDD, 80%+ coverage, each phase shippable.

**Out of scope:** analytics, teams, editing, hosted service. (Format conversion such as scale, pad-to-aspect, and re-encode is in scope because it is required for compliance, not creative editing.)

---

## 3. Assumptions (flagged)

| # | Assumption | Impact if wrong |
|---|---|---|
| A1 | Targets: macOS (Apple Silicon + Intel), Windows 10/11 x64, Linux x64 (Ubuntu 22.04+, Fedora 39+). | Fewer targets shrink CI and packaging work. |
| A2 | The user's Instagram is (or can become) a Business/Creator account linked to a Facebook Page they admin. | Without a Page link, local-file Reels upload may be unavailable [S]; Instagram drops to Assisted Manual. |
| A3 | "Facebook" means a Facebook **Page**, not a personal profile. Personal-profile video posting via API is not available [C]. | None; personal profiles are Assisted Manual only. |
| A4 | LinkedIn means the user's **personal** profile. Company Pages require a vetted product [L]. | Company Pages move to v2 or Assisted Manual. |
| A5 | Each user registers their own developer apps; we never ship a client secret. | N/A (hard constraint). |
| A6 | Videos are at most ~4 GB and 60 min in typical use; renditions are kept on disk until published, then cleaned per setting. | Disk-space policy and chunk sizing. |
| A7 | Default license is **GPL-3.0 open source** pending your answer (Q1). | Changes the ffmpeg shipping strategy and signing options. |
| A8 | The user's machine has a working Secret Service on Linux (GNOME Keyring or KWallet). | Without it, the app refuses to store tokens (fail closed) and shows a guide. |

---

## 4. Platform feasibility (researched December 2026)

### 4.1 Summary table

| Platform | Verdict | Free status | Key limitations | Auth model | Confidence |
|---|---|---|---|---|---|
| **Bluesky** | **(a) Full** | Free, no developer registration | 10 min, 300 MB (raised Aug 2026); 300-grapheme post text; email must be verified before first video; daily cap reported as 25 videos or 10 GB (unconfirmed) | AT Protocol OAuth: PAR + PKCE + **DPoP**; loopback native client; public-client sessions capped at **2 weeks** (re-auth). App password fallback. | Limits [L], OAuth [L] |
| **Mastodon** | **(a) Full** | Free; app self-registers per instance via `POST /api/v1/apps` (no BYO needed) | Default 99 MB video, 120 fps, 4K; **instance-specific**, read live from `/api/v2/instance`; 500 chars default | OAuth code flow; redirect must match registered URI (register a fixed loopback URI per instance) or OOB copy-paste; PKCE [S] | [L] |
| **YouTube** | **(a) Full, verify visibility at runtime** | Free | Uploads moved to a separate bucket on 2026-06-01, reported default **100 uploads/day/project**; other calls share 10,000 units/day [L]. Forced-private lock for unverified projects reportedly **lifted 2026-11-02** per Google's revision history [L/S, conflicting caches]. Custom thumbnails need a phone-verified channel [C]. OAuth app must be set to "In production" (unverified is fine for personal use) or refresh tokens die after 7 days [L]. | Google desktop OAuth: loopback any port + PKCE; desktop client secret still sent but is not confidential [L] | [L] |
| **Facebook Pages** | **(a) Own Page in dev mode** | Free | App in Development mode; only people with a role on the app can authorize, which is fine for single-user; no App Review needed for role holders [L]. Resumable video upload supported. | Facebook Login; **exact redirect URI match (strict mode)**; localhost auto-allowed in dev mode, port handling unconfirmed [S] | [L] |
| **Instagram Reels** | **(b) Limited** | Free | Professional (Business/Creator) account only [C]. Local file upload uses **resumable upload to `rupload.facebook.com`** (no public URL needed) [L], reportedly only on the Facebook Login path, which requires a linked Page [S]. 50 posts per rolling 24h (some accounts report 100; read `content_publishing_limit` live) [L]. Custom cover needs a public `cover_url`, so local app uses `thumb_offset` only [S]. | Same Meta app and login as Facebook Pages | [L/S] |
| **TikTok** | **(b) Limited** | Free | **Unaudited apps:** Direct Post forced to `SELF_ONLY`, the posting account must itself be private, and at most 5 users per 24h [L]. **Inbox upload (draft)** is not subject to the private-only rule; user finishes the post in the TikTok app [L]. Audit is free but requires ToS-compliant UX and is unlikely to be granted for a personal tool [S]. Mandatory compliance UI (privacy picker with no default, interaction toggles, commercial-content disclosure, music-usage consent) [L]. | Login Kit for Desktop: loopback `127.0.0.1` with **wildcard port** supported, PKCE required, **challenge is hex-encoded SHA-256** (non-standard) [L] | [L] |
| **LinkedIn** | **(b) Limited** | Free, self-serve "Share on LinkedIn" (`w_member_social`) | Personal profile only. Access tokens last **60 days**; programmatic refresh tokens only for approved apps, so re-auth every 60 days [L]. No PKCE for standard apps; client secret required [S]. Video via Videos API (initialize, upload 4 MB parts, finalize) then Posts API; max size conflicting (5 GB official vs 500 MB guides) [S]. Cannot read own posts with this scope, so post creation cannot be reconciled after a crash. | Exact redirect URI match; fixed port | [L/S] |
| **X** | **(c) Not feasible free** | Free tier closed to new developers 2026-02-06; pay-per-use credits (about $0.015 per post reported, more for posts with URLs) [L] | Every write billed; "Public Utility Apps" exemption does not apply to a personal publisher [S]. | N/A | [L] |

### 4.2 Per-platform limits used by the validator (seed values; live values override)

| Platform | Container / codecs | Max size | Duration | Aspect | Text limits | Thumbnail |
|---|---|---|---|---|---|---|
| Bluesky | MP4 H.264 + AAC recommended (MOV, WebM, MPEG accepted and transcoded server-side) | 300 MB | 10 min | any; send `aspectRatio` | 300 graphemes; hashtags as facets; alt text | Not supported; server generates |
| Mastodon | MP4 H.264 + AAC | instance (default 99 MB) | instance | any, max 4K | instance (default 500 chars) | `thumbnail` param on media upload |
| YouTube | MP4 H.264 + AAC recommended; most formats accepted | 256 GB | 12 h (verified channel; 15 min unverified) [C] | any; Shorts are 9:16 or 1:1 up to 3 min | Title 100 chars; description 5,000 bytes; tags 500 chars total | `thumbnails.set` (verified channel) |
| Facebook Page | MP4 H.264 + AAC | 10 GB [L] | 240 min [L] | any | ~63,206 chars | `thumb` upload [L] |
| Instagram Reels | MP4/MOV, H.264 or HEVC, AAC 48 kHz, 23 to 60 fps, max 1920 px wide | 300 MB vs 1 GB vs 100 MB (sources conflict) [S] | 3 s to 15 min [L] | 9:16 recommended | 2,200 chars, 30 hashtags, 20 mentions [C] | `thumb_offset` (ms) only for local upload [S] |
| TikTok | MP4/WebM/MOV, H.264 | 4 GB, 5 to 64 MB chunks [L] | from `creator_info` (`max_video_post_duration_sec`) | 9:16 recommended | 2,200 UTF-16 code units [L] | `video_cover_timestamp_ms` |
| LinkedIn | MP4 | 5 GB official vs 500 MB guides [S] | 3 s to 30 min (personal 15 min) [S] | 1:2.4 to 2.4:1 | 3,000 chars commentary | thumbnail upload in Videos API [S] |

Rule: seed values ship in `limits/*.json` with a `verified_on` date; adapters overwrite them with live values where an API exposes them (TikTok `creator_info`, Mastodon instance config, IG `content_publishing_limit`, YouTube quota errors).

### 4.3 Fallbacks evaluated

**Browser automation (Playwright on the user's logged-in browser profile): EXCLUDE from v1.**
- ToS: Meta, TikTok, X, and LinkedIn all prohibit automated access to their consumer UIs without permission. LinkedIn enforces aggressively and restricts accounts. This is a contract breach by the user, not a gray area.
- Ban risk: lands on the user's real, possibly monetized account. Detection uses fingerprinting, behavioral timing, and headless signals; evasion would be detection evasion and is out of bounds for this project.
- Brittleness: DOM and upload flows change on a weeks-scale cadence; 2FA, captchas, and "suspicious login" interstitials break unattended scheduled posts, which is the exact use case.
- Security: the app would hold session cookies, which are credential-equivalent and bypass the scoped-token model in Section 7.
- Recommendation: exclude. If you still want it later, it ships only as a separate, off-by-default plugin, never in the default build.

**Assisted Manual mode (INCLUDE, all platforms, the only X path):** the app renders a compliant file, copies the caption to the clipboard, opens the platform's official upload page in the system browser, and reveals the file in Finder/Explorer. The user posts and clicks "Mark as posted" (optionally pasting the URL). Status: `limited (manual)`. Zero ToS risk, zero cost.

**Free tunnel for Instagram `video_url` (cloudflared quick tunnel or similar): EXCLUDE.** It is a third-party relay (violates N1) and exposes the file at a public URL. Resumable upload makes it unnecessary. Documented as a contingency only if Phase 0 shows resumable upload is unavailable for the user's account type.

---

## 5. Architecture

### 5.1 App shell: Tauri 2 vs Electron

| Criterion | Tauri 2 (Rust core) | Electron (Node core) |
|---|---|---|
| Idle RAM / installer size | ~30 to 80 MB RAM; ~5 to 15 MB installer (excluding ffmpeg) | ~150 to 300 MB RAM; ~85 to 200 MB installer |
| Matters because | App must sit in the tray for scheduling | Same |
| Keychain | `keyring` crate: native Keychain, Credential Manager, Secret Service. Literal compliance with N4. | `keytar` archived; `safeStorage` encrypts a blob stored on disk with a keychain-held key. Arguably compliant, not literal. |
| Streaming chunked uploads | `reqwest` + `tokio`, zero-copy file streams, precise resume offsets | Fine with Node streams |
| ffmpeg | First-class sidecar support | Manual child-process management |
| IPC security | Capability allowlists per command; frontend cannot reach FS/network unless granted | Context isolation and preload discipline required |
| Video preview | **Weakness:** WebKitGTK on Linux needs GStreamer `gst-libav` for H.264; WKWebView/WebView2 fine | Bundled Chromium plays H.264 everywhere |
| E2E UI testing | WebDriver via `tauri-driver` on Windows and Linux only; **no macOS WebDriver** | Playwright on all three |
| Updater | `tauri-plugin-updater`, signed (minisign) static JSON on GitHub Releases | `electron-updater`, more mature, delta updates |

**Recommendation: Tauri 2.** The tray-resident scheduler, literal keychain compliance, and a Rust core suited to resumable uploads outweigh the preview and macOS E2E gaps. Mitigations: preview from an ffmpeg-generated low-res proxy (VP8/WebM or MJPEG frame strip) when the WebView cannot decode the source; run UI E2E on Linux and Windows and cover macOS with Rust-level E2E plus a manual smoke checklist.

**Stack:** Rust (stable, edition 2021), `tauri 2`, `tokio`, `reqwest` (rustls), `rusqlite` (bundled SQLite, WAL) + `rusqlite_migration`, `keyring 3`, `serde`, `thiserror`, `tracing`, `uuid` (v7), `time`, `sha2`, `p256` + `jsonwebtoken` (DPoP ES256), `wiremock`, `proptest`, `insta`, `tempfile`. UI: React 19, TypeScript, Vite, TanStack Query, `zod` for IPC payload validation, Vitest + Testing Library. Plugins: `updater`, `autostart`, `notification`, `dialog`, `shell` (sidecar), `single-instance`.

### 5.2 Process and module layout

```
UI (WebView, React)  --typed IPC commands/events-->  Rust core
                                                      |- commands/    thin IPC layer, input validation
                                                      |- db/          SQLite repo layer, migrations
                                                      |- secrets/     keychain abstraction
                                                      |- oauth/       PKCE, state, loopback listener, DPoP
                                                      |- adapters/    one module per platform + stub + manual
                                                      |- media/       ffmpeg locate/probe/render/thumbnail
                                                      |- queue/       job state machine, worker pool, retry
                                                      |- scheduler/   due-job timer, catch-up
                                                      |- http/        client, chunked/resumable upload, redaction
```

The UI is a view over SQLite state pushed via events (`job:updated`, `account:updated`, `render:progress`). All side effects live in Rust.

### 5.3 Platform adapter interface (each platform is a plugin)

Compile-time plugins (trait objects in a registry), not dynamic libraries: simpler, safer, testable.

```rust
// Interface sketch only (not implementation)
trait PlatformAdapter: Send + Sync {
    fn id(&self) -> PlatformId;
    fn capabilities(&self) -> Capabilities;           // auth kind, redirect mode, resumable?, thumbnail?, visibility options, seed limits
    fn setup_guide(&self) -> GuideRef;                // bundled markdown + verified_on date

    async fn begin_connect(&self, cfg: &ClientConfig, redirect: &LoopbackRedirect) -> Result<AuthRequest>;
    async fn complete_connect(&self, cb: CallbackParams, pending: PendingAuth) -> Result<NewAccount>;
    async fn refresh(&self, acct: &AccountCtx) -> Result<TokenSet>;
    async fn disconnect(&self, acct: &AccountCtx) -> Result<()>;   // remote revoke where supported

    async fn live_limits(&self, acct: &AccountCtx) -> Result<LiveLimits>;  // creator_info, instance config, publish quota
    fn validate(&self, media: &MediaInfo, meta: &ResolvedMetadata, limits: &LiveLimits) -> Vec<Issue>;
    fn rendition_spec(&self, media: &MediaInfo, limits: &LiveLimits) -> RenditionSpec;

    async fn upload(&self, job: &JobCtx, cp: Checkpoint, progress: ProgressSink) -> Result<Checkpoint>; // resumable
    async fn publish(&self, job: &JobCtx, cp: &Checkpoint) -> Result<RemoteRef>;
    async fn poll(&self, job: &JobCtx, remote: &RemoteRef) -> Result<PollOutcome>;
    async fn reconcile(&self, job: &JobCtx, cp: &Checkpoint) -> Result<Reconciled>; // idempotency after crash
    fn normalize_error(&self, e: &HttpFailure) -> PublishError;
}

enum PublishError {
    NeedsReauth,                         // 401, invalid_grant, revoked
    RateLimited { retry_after: Duration },
    QuotaExhausted { resets_at: OffsetDateTime },
    Transient,                           // 5xx, network, timeout
    Validation(String),                  // permanent: fix input
    Restricted(Limitation),              // private-only / draft-only imposed by platform
    RemoteProcessingFailed(String),
    OutcomeUnknown,                      // non-idempotent step, cannot reconcile
}
```

A shared **conformance test suite** runs against every adapter with `wiremock` fixtures: connect, refresh, expired token, 429 with Retry-After, quota error, mid-upload crash and resume, remote processing failure, and duplicate-publish reconciliation.

### 5.4 OAuth module

- **Redirect modes per platform:** `RandomPort` (Google, TikTok wildcard, AT Protocol) or `FixedPort(n)` (Meta, LinkedIn, Mastodon). Fixed port defaults to an uncommon port (for example 53682), user-editable, shown verbatim in the setup guide for pasting into the developer console. If the port is busy, fail with a clear message rather than silently picking another.
- **PKCE** S256 everywhere it is supported; TikTok variant uses hex encoding. Fresh verifier per attempt.
- **AT Protocol:** handle to DID to PDS to authorization server discovery, PAR, DPoP (ES256 key per account, private key in keychain), server-issued DPoP nonces, loopback `client_id` of `http://localhost` with `redirect_uri` on `http://127.0.0.1:<port>`. Evaluate `atrium-oauth` crate in Phase 0 before writing our own [S].
- **Mastodon:** register once per instance with a fixed loopback redirect; store `client_id` in SQLite, `client_secret` in keychain; OOB copy-paste as fallback.
- **System browser only** (RFC 8252; Google blocks embedded WebViews).

### 5.5 ffmpeg pipeline

**Locate:** (1) user-configured path, (2) bundled sidecar, (3) `PATH`. Record version, `-buildconf` (GPL or LGPL), and available encoders in settings.

**Shipping strategy depends on Q1:**
- **If GPL-3.0 (default):** bundle a static GPL build with `libx264` as a Tauri sidecar per OS. Provide source offer and license file. Clean.
- **If closed source:** do not bundle GPL. Options in order: (a) detect a user-installed ffmpeg (no distribution, no license issue for us), (b) one-click first-run download of an LGPL build into the app data folder with checksum pinning, encoding via platform hardware encoders (`h264_videotoolbox`, `h264_mf`, `h264_nvenc`, `h264_qsv`, `h264_amf`, `h264_vaapi`), (c) Cisco `libopenh264` fetched at runtime from Cisco (patent license only covers Cisco's binaries; bundling is disputed).
- **H.264/AAC patents:** low practical risk for free distribution, not zero. [S] Not legal advice; flag for review if this is ever monetized.

**Render plan:**
1. `ffprobe` the source to `MediaInfo` (codec, dimensions, rotation, fps, duration, bitrate, audio).
2. Each enabled adapter emits a `RenditionSpec` (codec, max dimension, aspect handling, fps cap, size cap, audio).
3. Specs are **canonicalized and hashed**; identical specs share one file (for example a 1080x1920 H.264/AAC file under 300 MB serves Bluesky, Instagram, and TikTok).
4. **Passthrough first:** if the source already satisfies a spec, remux with `-c copy` (seconds, no quality loss).
5. Size-capped specs use two-pass bitrate targeting: `video_kbps = (cap_bytes * 8 * 0.95 / duration_s) / 1000 - audio_kbps`.
6. Aspect mismatch defaults to pad (letterbox); crop-to-fill is an explicit per-platform option. No other editing.
7. Thumbnails: user image (validated, resized per platform) or a frame grab at a chosen timestamp.
8. Concurrency: one transcode at a time by default (CPU-bound), progress parsed from `-progress pipe:1`.

**ffmpeg hardening:** arguments passed as an array, never through a shell; `-protocol_whitelist file` to block HLS/concat SSRF tricks in crafted inputs; output only into the app's renditions directory; kill on cancel and on app exit.

### 5.6 Job queue (in-process, persisted in SQLite)

- **One job per (video, account, batch).** Jobs are independent; a failure never blocks siblings (partial-failure handling by construction).
- **Worker pool** (Tokio): global upload concurrency 3, max 1 per account, 1 transcode. Jobs claim work with an atomic `UPDATE ... WHERE status = ? RETURNING` and a `heartbeat_at` column.
- **State machine** (pure function, property-tested): `scheduled -> pending -> processing{transcoding, uploading, remote_processing, publishing} -> published | limited | failed | needs_reauth`, plus `canceled`. Illegal transitions are rejected and logged.
- **Checkpoints:** after every durable remote step, persist `checkpoint_json` (upload session URI and confirmed offset, TikTok `publish_id`, IG container id, LinkedIn part ETags, pre-generated Bluesky record key) before proceeding.
- **Retry policy:** exponential backoff with full jitter (base 30 s, cap 1 h, max 8 attempts) for `Transient`; honor `Retry-After` for `RateLimited`; reschedule to `resets_at` for `QuotaExhausted` (YouTube resets at midnight Pacific); `NeedsReauth` parks the job and auto-resumes after reconnect; `Validation` fails permanently with a fix hint.
- **Resume after crash or quit:** on launch, jobs in `processing` with a stale heartbeat are resumed from their checkpoint.

**Idempotency per platform (no double posts):**

| Platform | Mechanism |
|---|---|
| YouTube | Resumable session status query (`PUT` with `Content-Range: bytes */N`) returns the created video if the upload completed. |
| Bluesky | Pre-generate the TID record key and persist it; `createRecord` with that `rkey`; a conflict means already posted, confirm via `getRecord`. |
| Mastodon | `Idempotency-Key` header on `POST /api/v1/statuses` (persisted key). |
| TikTok | `publish_id` persisted; status fetch decides. |
| Instagram | Container id persisted; container `status_code` shows `PUBLISHED` if `media_publish` already succeeded. |
| Facebook Page | Video id from the start phase persisted; status fetch decides. |
| LinkedIn | Post creation is not reconcilable with `w_member_social`. If a crash lands between send and response, the job goes to `failed` with reason `outcome_unknown` and the UI asks the user to check before retrying. Never auto-retried. |

### 5.7 Local scheduler

- Single Tokio task: sleeps until the earliest `scheduled_at` (or 60 s, whichever is sooner), re-arms on any schedule change, and on OS resume-from-sleep events.
- All times stored in UTC with the user's IANA zone captured at creation for display.
- **Catch-up on launch:** jobs whose `scheduled_at` has passed are handled per setting: `ask` (default, one dialog listing missed posts), `publish_now`, or `skip_if_late_by > N hours` (then they go back to draft).
- **Honest limits shown in UI:** "Scheduled posts only go out while Fanout is running and the computer is awake." Optional tray mode, launch at login, and a keep-awake hold only while an upload is in progress.
- Single-instance lock prevents two app copies running the same queue.

### 5.8 Status model (user-facing)

| Status | Meaning | User action |
|---|---|---|
| `scheduled` | Waiting for its time | Edit, cancel, publish now |
| `pending` | Due, waiting for a worker | Cancel |
| `processing` | Sub-phase: transcoding, uploading (percent), remote processing, publishing | Cancel (before publishing) |
| `published` | Live and public as requested | Open on platform |
| `limited` | Succeeded with platform-imposed reduction: `private_only`, `draft_inbox`, or `manual` | Follow the hint (for example "Open TikTok app to finish") |
| `failed` | Permanent or retries exhausted; carries normalized code and message | Retry, edit metadata, retry |
| `needs_reauth` | Token expired or revoked | Reconnect (job resumes automatically) |
| `canceled` | User canceled | Re-enqueue |

`limited` is set from the **effective** state returned by the platform (for example YouTube `status.privacyStatus` in the insert response), never assumed.

---

## 6. Data model (SQLite)

No secrets in any table. All ids are UUID v7 text. Timestamps are UTC ISO-8601.

**ClientCredential** (per platform developer app; added because BYO credentials must be modeled)
- `id`, `platform`, `client_id`, `secret_ref` (keychain key name or null), `redirect_mode` (`random`/`fixed`), `redirect_port`, `instance_url` (Mastodon), `created_at`, `updated_at`. UNIQUE(`platform`, `instance_url`).

**ConnectedAccount**
- `id`, `platform`, `credential_id` FK, `remote_account_id`, `handle`, `display_name`, `avatar_path`, `server_url` (PDS or instance), `scopes_granted`, `token_ref` (keychain key prefix), `access_expires_at`, `refresh_expires_at`, `status` (`active`, `needs_reauth`, `disconnected`), `live_limits_json`, `live_limits_at`, `created_at`, `updated_at`. UNIQUE(`platform`, `remote_account_id`).

**Video**
- `id`, `source_path`, `source_sha256`, `size_bytes`, `duration_ms`, `width`, `height`, `rotation`, `fps`, `vcodec`, `acodec`, `title`, `description`, `hashtags_json`, `thumbnail_path`, `thumbnail_frame_ms`, `state` (`draft`, `ready`, `archived`), `created_at`, `updated_at`.

**Rendition**
- `id`, `video_id` FK, `spec_hash`, `spec_json`, `path`, `size_bytes`, `duration_ms`, `status` (`pending`, `rendering`, `ready`, `failed`), `passthrough` bool, `error`, `created_at`. UNIQUE(`video_id`, `spec_hash`).

**PublishJob** (per video per platform account)
- `id`, `batch_id`, `video_id` FK, `account_id` FK, `platform`, `rendition_id` FK null, `override_json` (per-platform title, description, hashtags, thumbnail, visibility, platform-specific fields such as TikTok privacy and disclosure), `resolved_metadata_json` (immutable snapshot at enqueue), `status`, `phase`, `progress_pct`, `limitation`, `visibility_requested`, `visibility_effective`, `scheduled_at`, `scheduled_tz`, `attempt`, `max_attempts`, `next_attempt_at`, `heartbeat_at`, `idempotency_key`, `checkpoint_json`, `remote_id`, `remote_url`, `error_code`, `error_message` (redacted), `created_at`, `updated_at`, `published_at`. UNIQUE(`batch_id`, `video_id`, `account_id`). Index on (`status`, `scheduled_at`), (`status`, `next_attempt_at`).

**JobEvent** (append-only audit for the dashboard timeline)
- `id`, `job_id` FK, `at`, `from_status`, `to_status`, `phase`, `detail` (redacted).

**QuotaLedger** (local accounting, YouTube in particular)
- `credential_id`, `bucket`, `window_start`, `units_used`. Pre-flight check refuses to start an upload that would exceed the known quota.

**AppSettings** (typed key/value)
- `catchup_policy`, `catchup_skip_hours`, `tray_mode`, `launch_at_login`, `keep_awake_during_upload`, `ffmpeg_path`, `ffmpeg_source`, `renditions_dir`, `rendition_retention_days`, `max_upload_concurrency`, `max_transcode_concurrency`, `log_level`, `schema_version`.

**Keychain layout:** service `app.fanout.desktop`; account keys `cred:<credential_id>:client_secret`, `acct:<account_id>:access`, `acct:<account_id>:refresh`, `acct:<account_id>:dpop_key`, `acct:<account_id>:app_password`. One secret per entry keeps each under the Windows Credential Manager 2,560-byte blob limit.

---

## 7. Security

1. **PKCE + state:** 32-byte random `state` and verifier per attempt; state compared in constant time; single use; bound to the platform and credential that started it.
2. **Loopback listener:** bind `127.0.0.1` only (not `localhost`, not `0.0.0.0`); exact path `/callback`; validate `Host` header equals `127.0.0.1:<port>` (DNS-rebinding defense); accept the first request carrying a valid state, then shut down; 5-minute timeout; ignore and count other requests, abort after 10; response page is static, reflects no parameters, sends `Cache-Control: no-store` and a strict CSP.
3. **Token storage:** OS keychain only, via the `secrets` module. **Fail closed** if the keychain is unavailable; no plaintext or "encrypted file" fallback.
4. **Least-privilege scopes:**
   - YouTube: `youtube.upload`, `youtube.readonly` (channel identity and effective privacy check).
   - TikTok: `user.info.basic`, `video.upload` (inbox), `video.publish` only if the user enables direct post.
   - Meta: `pages_show_list`, `pages_read_engagement`, `pages_manage_posts`, `instagram_basic`, `instagram_content_publish`; `business_management` only if Page listing needs it [S].
   - LinkedIn: `openid`, `profile`, `w_member_social`.
   - Mastodon: `profile`, `write:media`, `write:statuses`.
   - Bluesky: granular scopes for post creation and blob upload if the PDS supports them, else `atproto transition:generic` [S].
5. **Disconnect:** call the remote revoke endpoint where one exists (Google, Mastodon, TikTok, Meta `DELETE /me/permissions`, AT Protocol revocation), then delete every keychain entry for the account, then mark the row `disconnected`. Pending jobs for that account are canceled.
6. **No secrets in logs:** a `tracing` layer redacts `Authorization`, `DPoP`, `access_token`, `refresh_token`, `code`, `code_verifier`, `client_secret`, `password`, and signed upload URLs; request and response bodies are never logged. Unit-tested with canary strings.
7. **User-supplied client secrets:** entered in a masked field, written straight to the keychain from Rust, never echoed back to the UI (only "set" or "not set"), never in SQLite, never exported. The UI warns that desktop secrets are not truly confidential and that the developer app should be scoped to this use only.
8. **WebView hardening:** strict CSP, no remote content loaded, Tauri capabilities limit the UI to the app's own commands, external links open only `https://` via the shell allowlist, file access only through Rust commands with path validation.
9. **Supply chain:** `cargo audit`, `cargo deny` (licenses and advisories), `npm audit` in CI; pinned ffmpeg binary checksums.
10. **Local data:** SQLite and logs created with user-only permissions (0600 on Unix).

---

## 8. UI flow

1. **First run:** keychain health check, ffmpeg detection (with download or locate options per Q1), choose renditions folder.
2. **Platform setup wizard** (per platform):
   1. "Free-tier reality" card: what works, what is limited, what it costs (for example "TikTok: drafts go to your TikTok inbox; public direct posting requires an app audit").
   2. Step-by-step developer-app creation with screenshots, the exact redirect URI to paste (computed, copy button), scopes to enable, and dev-mode or "In production" instructions (YouTube).
   3. Paste client ID and secret (skipped for Bluesky and Mastodon).
   4. Connect: opens the system browser; the app shows a waiting state with cancel.
   5. Verify: fetch identity and live limits, show them, and flag problems (unverified YouTube channel means no custom thumbnails, private TikTok account required for direct post, Instagram not linked to a Page).
   Each guide shows a "last verified" date and a link to the official docs.
3. **Accounts screen:** connected accounts with token expiry countdowns (LinkedIn 60 days, Bluesky 2 weeks, Google 7 days if still in Testing), reconnect and disconnect.
4. **Compose:** drop zone, probe summary, shared metadata form (title, description, hashtag chips, thumbnail from file or frame picker), platform toggles, per-platform override tabs with live counters (graphemes for Bluesky, UTF-16 for TikTok), traffic-light validation per platform with one-click fixes (render rendition, trim caption), per-platform preview (aspect frame, caption truncation), TikTok compliance block (privacy picker without default, interaction toggles, commercial disclosure, music-usage consent line).
5. **Publish or schedule:** now, or date-time in local zone (UTC shown on hover); optional per-platform stagger.
6. **Dashboard:** grid of videos by platform with status chips, progress, normalized error text, and actions (retry failed, reconnect, open on platform, cancel, mark posted for manual); job timeline from JobEvent; OS notifications on publish and failure.
7. **Settings:** credentials, scheduling and catch-up, tray and autostart, ffmpeg details, storage cleanup, log folder and redacted log export.

---

## 9. Phased plan (each phase shippable, TDD, 80%+ coverage)

TDD rule for every phase: write failing tests first (unit, then adapter conformance, then integration), implement to green, refactor. Coverage gates in CI: `cargo llvm-cov` at 80% lines for the core crate, Vitest at 80% for the UI; glue (`main.rs`, generated bindings) excluded.

### Phase 0: Verification spike and scaffold (no product features)
- Verify every [S]/[L] item against vendor pages with real dev apps: YouTube effective privacy from an unverified project, upload quota bucket; TikTok unaudited inbox and direct-post behavior and hex PKCE; Meta localhost port handling, IG resumable on the FB Login path, `thumb_offset`; LinkedIn Videos API vs legacy assets path with `w_member_social`; Bluesky loopback client and 2-week session; Mastodon PKCE.
- Output: `docs/verification-2026-12.md` updating Section 4; go or no-go per platform.
- Scaffold: `src-tauri/` and `ui/` workspaces, CI matrix (macOS, Windows, Ubuntu), lint (`clippy -D warnings`, `rustfmt`, ESLint, Prettier), coverage gates, `cargo deny`.
- Files: `Cargo.toml` (workspace), `src-tauri/tauri.conf.json`, `src-tauri/capabilities/default.json`, `.github/workflows/ci.yml`, `deny.toml`, `ui/package.json`, `ui/vite.config.ts`.
- Exit: empty app launches on all three OSes from CI artifacts.

### Phase 1: Core shell, SQLite, keychain, settings, logging
- `src-tauri/src/db/{mod.rs, pool.rs, migrations/0001_init.sql}`, `db/repo/{settings.rs, credentials.rs, accounts.rs}`
- `src-tauri/src/secrets/{mod.rs (SecretStore trait), keychain.rs, memory.rs (test double)}`
- `src-tauri/src/logging.rs` (redaction layer), `src-tauri/src/commands/settings.rs`
- `ui/src/routes/Settings.tsx`, `ui/src/lib/ipc.ts` (zod-validated)
- Tests: migration up from empty, repo CRUD, keychain round-trip per OS in CI (Linux via `dbus-run-session` + gnome-keyring), fail-closed when keychain unavailable, redaction canaries.
- Exit: settings persist; a test secret round-trips through each OS keychain.

### Phase 2: Bluesky end to end (vertical slice)
- `src-tauri/src/oauth/{pkce.rs, state.rs, loopback.rs, browser.rs, dpop.rs, atproto.rs}`
- `src-tauri/src/media/{locate.rs, probe.rs}` (passthrough only in this phase)
- `src-tauri/src/adapters/bluesky/{mod.rs, auth.rs, upload.rs (service auth + video service upload + job status poll), post.rs (rkey, facets for hashtags), errors.rs}`
- `src-tauri/src/commands/{accounts.rs, videos.rs, jobs.rs}` (publish now only)
- `ui/src/routes/{Accounts.tsx, Compose.tsx, Dashboard.tsx}` minimal
- Tests: loopback hardening (wrong host, wrong state, replay, timeout), DPoP nonce retry, wiremock Bluesky flows, grapheme counting, idempotent rkey reconcile.
- Exit: connect Bluesky, drop a compliant MP4, publish, see `published` with a link.

### Roadmap rework (2026-12-11)

The user asked for the short-form video platforms first, on Windows. Phases 3 onward were
reordered: YouTube, then Meta, then TikTok, then the media pipeline, then more platforms.
Bluesky stays. Mastodon moves to Phase 7. Every phase ends with a green windows-installer
artifact the user can install. Each phase starts with a short check of the vendor docs and the
user's real account, since Phase 0 live verification is still open.

| Phase | What ships | What the user does once |
|---|---|---|
| **3. Platform framework + YouTube (Shorts)** | Registry dispatch (`adapters/registry.rs`), generic OAuth2 + PKCE client (`oauth/oauth2.rs`), Accounts page listing every platform, YouTube resumable upload with title, description, privacy, made-for-kids, Shorts hint, `limited(private_only)` | Google Cloud project, YouTube Data API v3, Desktop OAuth client, consent screen In production (`docs/setup/youtube.md`) |
| **4. Instagram (assisted posting)** | Changed 2026-12-12 at the user's request: Facebook dropped; Instagram is Assisted Manual. Add account by username (no keychain), Compose checks Reels limits, Dashboard **Post on Instagram** (copies caption, opens instagram.com, reveals the file) and **Mark as posted** (`limited(manual)`, optional reel link). The automatic Meta API version (Facebook Login, rupload, FB Page) is kept on branch `phase-4-meta` | Nothing: no developer app, no Page, no account type change |
| **5. TikTok** | Login Kit desktop (hex PKCE, wildcard port), draft-to-inbox only (2026-12-12: no direct post, so no `creator_info` or compliance UI in Fanout; TikTok shows its own when the user posts the draft), built-in client, Copy caption | TikTok developer app (sandbox or reviewed); drafts land in the TikTok inbox |
| **6. Short-form media pipeline** | 9:16 or per-platform renditions (pad or crop, fps and size caps, H.264/AAC), cover frame picker, per-platform validation panel | None |
| **7. More short-form platforms** | API: LinkedIn (personal), Mastodon. Assisted Manual: X, Snapchat Spotlight, Threads, Pinterest (Threads needs a public video URL [S], Pinterest needs app review [S]; verify first) | Per platform setup guide |
| **8. Scheduling, tray, catch-up** | As the original Phase 9 below | None |
| **9. Packaging** | Code signing (SignPath, free for open source), auto-update | None |

The original Phase 3 to 10 sections below are kept for their file and test detail; where they
conflict with this table, the table wins. The original Meta (Instagram + Facebook Page) phase
below is superseded by row 4.

### (original) Phase 3: Adapter abstraction, Mastodon, stub platform, E2E harness
- Extract `src-tauri/src/adapters/{mod.rs (trait), registry.rs, errors.rs, conformance.rs}`; refit Bluesky.
- `src-tauri/src/adapters/mastodon/{mod.rs, register.rs, upload.rs (v2 media async + poll), status.rs}`
- `src-tauri/src/adapters/stub/mod.rs` (configurable failure injection: 429, 5xx, crash points, quota, auth expiry)
- `src-tauri/tests/e2e_stub.rs` (drop, render, upload, publish, kill mid-upload, resume)
- Tests: the conformance suite passes for Bluesky, Mastodon, and stub.
- Exit: publish one video to Bluesky and Mastodon in one action.

### (original) Phase 4: Queue robustness and YouTube
- `src-tauri/src/queue/{state_machine.rs, worker.rs, backoff.rs, claim.rs, recovery.rs}`
- `src-tauri/src/http/{client.rs, resumable.rs, chunked.rs}`
- `src-tauri/src/adapters/youtube/{mod.rs, auth.rs, upload.rs (resumable session), thumbnail.rs, quota.rs, errors.rs}`; `db/repo/quota.rs`
- UI: per-job retry, retry all failed for a video, progress bars, `needs_reauth` reconnect flow.
- Tests: proptest state machine (no illegal transitions, every failure path terminal or retryable), backoff bounds, crash-resume at each checkpoint, quota exhaustion reschedule, effective-privacy maps to `limited`.
- Exit: partial failure demo: YouTube fails, Bluesky and Mastodon succeed, retry only YouTube.

### (original) Phase 5: Media pipeline
- `src-tauri/src/media/{spec.rs (canonical spec + hash), plan.rs (dedupe), render.rs (two-pass, pad/crop, fps cap), thumbnail.rs, proxy.rs (preview), progress.rs, sidecar.rs or download.rs (per Q1)}`
- `src-tauri/limits/*.json` seed limits with `verified_on`
- UI: per-platform validation panel, frame picker, preview with aspect overlay.
- Tests: spec hashing and dedupe, bitrate math, generated fixtures via `ffmpeg -f lavfi testsrc` (portrait, landscape, rotated, VFR, no-audio, oversize), `-protocol_whitelist` enforcement.
- Exit: one 4K landscape source yields correct renditions for every enabled platform.

### (original) Phase 6: Meta (Facebook Page + Instagram Reels)
- `src-tauri/src/adapters/meta/{auth.rs (FB Login, long-lived user token, Page tokens), pages.rs, facebook_video.rs (resumable), instagram_reels.rs (container, rupload, status poll, media_publish), limits.rs (content_publishing_limit), errors.rs}`
- Guides: `ui/src/guides/{meta.md}` covering dev-mode app, roles, Page linking, fixed redirect URI.
- Tests: container lifecycle, rupload offset resume, publish reconcile via container `status_code`, quota exhaustion.
- Exit: post to own Page and linked Instagram from one connection.

### (original) Phase 7: TikTok
- `src-tauri/src/adapters/tiktok/{auth.rs (hex PKCE, wildcard loopback), creator_info.rs, inbox.rs, direct_post.rs, chunks.rs, status.rs, errors.rs}`
- UI: TikTok compliance block; mode switch (draft-to-inbox default, private direct post).
- Tests: chunk math, `unaudited_client_can_only_post_to_private_accounts` mapping to an actionable error, `limited(draft_inbox)` and `limited(private_only)`.
- Exit: draft lands in the TikTok inbox; private direct post works with a private account.

### (original) Phase 8: LinkedIn
- `src-tauri/src/adapters/linkedin/{auth.rs, videos.rs (initialize, parts, finalize, AVAILABLE poll), posts.rs, legacy_assets.rs (fallback if Phase 0 says so), errors.rs}`
- Tests: ETag ordering, 60-day expiry warning, `outcome_unknown` path.
- Exit: video post on personal profile.

### (original) Phase 9: Scheduling, catch-up, tray, Assisted Manual
- `src-tauri/src/scheduler/{mod.rs, timer.rs, catchup.rs, power.rs (resume events, keep-awake)}`, `src-tauri/src/tray.rs`
- `src-tauri/src/adapters/manual/mod.rs` (X and any platform: clipboard, open URL, reveal file, mark posted)
- UI: schedule picker, catch-up dialog, tray menu, OS notifications.
- Tests: fake clock for due times, DST boundaries, catch-up policies, sleep/resume rearm.
- Exit: schedule three platforms, quit, relaunch after the time, catch-up dialog publishes them.

### (original) Phase 10: Packaging and distribution
- `src-tauri/tauri.conf.json` bundle targets (DMG, MSI/NSIS, AppImage, deb, rpm), updater config, `.github/workflows/release.yml` (build matrix, minisign signing, `latest.json`), `docs/INSTALL.md` (unsigned-install steps per OS), third-party license bundle including ffmpeg.
- Exit: tagged release produces installers; an older build auto-updates to it.

---

## 10. Testing strategy

- **Unit:** pure logic (state machine, backoff, spec hashing, limit validation, text counting, redaction) with `proptest` where inputs are unbounded.
- **Adapter contract tests:** `wiremock` server per adapter using sanitized fixture transcripts; the shared conformance suite runs for every adapter; snapshot request shapes with `insta` to catch accidental API drift.
- **Integration:** real SQLite in a temp dir, in-memory `SecretStore`, real ffmpeg on generated clips.
- **E2E (core):** `tests/e2e_stub.rs` drives drop, render, upload, publish, crash, resume, and retry through the stub platform with no network.
- **E2E (UI):** WebDriver via `tauri-driver` on Linux and Windows CI against the stub platform; macOS covered by core E2E plus a manual smoke checklist.
- **Live smoke (manual, never in CI):** gated by `FANOUT_LIVE=1`, using dedicated test accounts: a private YouTube test channel, a private TikTok account (sandbox where available), a dev-mode Meta app with a test Page, a throwaway Bluesky and Mastodon account, and a personal LinkedIn test profile.
- **Optional local servers:** a local Mastodon or AT Protocol PDS in Docker for deeper integration later [S on effort].

---

## 11. Distribution

| OS | Unsigned v1 reality | Signed option | Cost |
|---|---|---|---|
| macOS | Ad-hoc signed by Tauri (required on Apple Silicon). Gatekeeper blocks first launch; user approves in System Settings, Privacy & Security, "Open Anyway". | Developer ID + notarization | **$99/year** (Apple Developer Program) |
| Windows | SmartScreen "Unknown publisher" warning; "More info", "Run anyway". Reputation builds slowly. | (a) **SignPath Foundation: free for qualifying open-source projects** [L]; (b) Azure Trusted Signing (about $10/month) [L]; (c) OV certificate (about $200 to $400/year) | Free only via (a) |
| Linux | No signing needed. AppImage, deb, rpm. Optional Flathub (free; needs Secret Service portal permission). | N/A | Free |

- **Auto-update (free):** `tauri-plugin-updater` reading a static `latest.json` from GitHub Releases; updates are verified with our own minisign key (independent of OS signing). Linux auto-update only for AppImage; deb and rpm via manual or a free repo later.
- **Free channels:** GitHub Releases, Homebrew cask, winget, Scoop.
- **Recommendation:** v1 ships unsigned with a clear `INSTALL.md`; if Q1 is open source, apply to SignPath for free Windows signing. Apple notarization is the only unavoidable cost if you want a frictionless macOS install; it is optional.

---

## 12. Risks and mitigations

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Free-tier policy change (precedents: X closed free tier Feb 2026; YouTube upload bucket June 2026) | High | Platform loses automation | Adapters isolated; live limits read from APIs; seed limits dated; Assisted Manual is the universal fallback; Phase 0 verification doc refreshed each release. |
| Private-only or draft-only restrictions (TikTok unaudited; YouTube if the Nov 2026 change is reversed or not live) | High (TikTok), Medium (YouTube) | Posts not public | Detect effective visibility from responses; surface `limited` with exact next step; never claim public when it is not. |
| Token expiry (LinkedIn 60 days, Bluesky 2 weeks, Google 7 days in Testing) | Certain | Scheduled posts fail | Proactive refresh; expiry countdown and pre-schedule warning if a token expires before `scheduled_at`; `needs_reauth` auto-resume; wizard instructs YouTube "In production". |
| App review needed for personal use | Medium | Platform blocked | Design entirely around dev mode, self-serve products, and the user's own assets; the wizard states plainly what requires review. |
| Quota exhaustion (YouTube 100 uploads/day, IG 50/24h, Bluesky daily cap) | Low for a single user | Delayed posts | Local quota ledger, pre-flight checks, reschedule to reset time. |
| Platform ToS | Low with official APIs only | Account action | No scraping, no browser automation, compliance UI for TikTok, user's own developer apps. |
| Meta dev-mode app disabled for inactivity or missing annual data-use checkup [S] | Medium | Meta adapter stops | Wizard and Accounts screen surface Meta app health errors with a fix link. |
| Exact-redirect platforms and port conflicts | Medium | Connect fails | Fixed, user-editable port; clear "port in use" error; OOB fallback for Mastodon. |
| Linux keychain missing (minimal WMs, headless) | Medium on Linux | Cannot store tokens | Fail closed with install guide; no insecure fallback. |
| WebKitGTK cannot preview H.264 | Medium on Linux | No preview | ffmpeg proxy preview or frame strip. |
| ffmpeg licensing and codec patents | Low | Legal exposure | Strategy per Q1; license bundle; legal review before any monetization. |
| Duplicate posts after crash | Low | Embarrassment | Checkpoints plus per-platform reconcile; LinkedIn `outcome_unknown` requires a human. |
| Machine asleep or app closed at schedule time | Certain at times | Late posts | Honest UI copy, catch-up policy, tray and autostart, keep-awake only during uploads. |
| Large files fill disk | Medium | Render failures | Pre-flight free-space check; rendition retention policy; dedupe. |

---

## 13. Open questions (only those that change the architecture)

1. **License: open source (GPL-3.0) or closed source?** Default assumed: GPL-3.0. It decides (a) bundling a GPL ffmpeg with `libx264` vs detect-or-download LGPL with hardware encoders, and (b) eligibility for free Windows signing via SignPath.
2. **X: Assisted Manual only (default), or also build an optional pay-per-use adapter** that you fund with your own X credits (about $0.015 per post, plus media costs [S])? This breaks zero-cost only if you opt in.
3. **Bluesky auth default: OAuth (scoped, but re-auth every 2 weeks for a public client) or app password (long-lived, coarser)?** Default assumed: OAuth, with app password as an opt-in for unattended scheduling.
4. **TikTok default: draft-to-inbox (public post finished in app) or private direct post?** Default assumed: draft-to-inbox.
5. **Is your Instagram a Business/Creator account linked to a Facebook Page you admin?** If not, Instagram is Assisted Manual in v1.

Not blocking (defaults chosen): React for UI, all three OSes in v1, Facebook Page (not profile), LinkedIn personal (not company).

---

## 14. Sources

- YouTube: [Revision History](https://developers.google.com/youtube/data/revision_history), [Videos reference](https://developers.google.com/youtube/v3/docs/videos?hl=en), [videos.insert](https://developers.google.com/youtube/v3/docs/videos/insert?authuser=1), [ShipContent: uploads no longer forced private](https://www.shipcontent.com/blog/youtube-api-uploads-no-longer-forced-private), [timetopost: quota change](https://timetopost.co/blog/how-to-upload-videos-youtube-api/), [Reelspan: upload quota](https://reelspan.com/blog/youtube-api-upload-quota), [Google OAuth for desktop apps](https://developers.google.com/youtube/data/guides/auth/installed-apps), [7-day refresh expiry thread](https://groups.google.com/g/adwords-api/c/fEc8gZrW4M4), [desktop client secret discussion](https://discuss.google.dev/t/is-it-ok-to-put-a-client-secret-in-a-desktop-app/296820.md)
- TikTok: [Content Sharing Guidelines](https://developers.tiktok.com/docs/en/content-sharing-guidelines), [Login Kit for Desktop](https://developers.tiktok.com/doc/login-kit-desktop), [Outstand: first post is private](https://www.outstand.so/blog/tiktok-content-posting-api), [Reeling: Direct Post vs Inbox](https://reeling.app/blog/tiktok-content-posting-api-guide), [PostZen TikTok guide](https://www.postzen.dev/blog/tiktok-api)
- Instagram / Meta: [Resumable uploads](https://developers.secure.facebook.com/documentation/instagram-platform/content-publishing/resumable-uploads), [IG User Media](https://developers.facebook.com/docs/instagram-platform/instagram-graph-api/reference/ig-user/media/), [Instagram Platform overview](https://developers.facebook.com/documentation/instagram-platform/overview), [fbsamples Reels publishing](https://github.com/fbsamples/reels_publishing_apis/blob/main/insta_reels_publishing_api_sample/README.md), [Publishing limit 50 vs 100](https://social-api.ai/blog/instagram-accounts-are-limited-to-100-api-published-posts), [Page Videos reference](https://developers.facebook.com/docs/graph-api/reference/page/videos/), [Page posting without App Review](https://www.creatoros.ca/blog/facebook-graph-api-page-posting-without-app-review/), [Strict URI matching](https://developers.facebook.com/blog/post/2017/12/18/strict-uri-matching/), [Facebook Login security](https://developers.facebook.com/docs/facebook-login/security)
- X: [Blotato: X API pricing Dec 2026](https://www.blotato.com/blog/twitter-api-pricing), [Postproxy: X API pricing 2026](https://postproxy.dev/blog/x-api-pricing-2026/), [Breakreach: X API 2026](https://www.breakreach.com/developers/x-api)
- LinkedIn: [Videos API](https://learn.microsoft.com/en-us/linkedin/marketing/community-management/shares/videos-api?view=li-lms-2026-06), [Programmatic refresh tokens](https://learn.microsoft.com/en-us/linkedin/shared/authentication/programmatic-refresh-tokens), [Authorization code flow](https://learn.microsoft.com/en-us/linkedin/shared/authentication/authorization-code-flow), [w_member_social scope guide](https://flaghand.com/docs/guides/linkedin-api-personal-profile)
- Bluesky / AT Protocol: [TechCrunch: 10-minute videos](https://techcrunch.com/2026/08/26/bluesky-now-lets-you-upload-10-minute-long-videos/), [Dataconomy: 300 MB](https://dataconomy.com/2026/08/27/bluesky-video-upload-limit-10-minutes-300mb/), [AT Protocol OAuth spec](https://atproto.com/specs/oauth), [OAuth patterns](https://atproto.com/guides/oauth-patterns)
- Mastodon: [OAuth methods](https://docs.joinmastodon.org/methods/oauth), [OAuth spec](https://docs.joinmastodon.org/spec/oauth), [Apps API](https://docs.joinmastodon.org/methods/apps), [Media limits guide](https://guerilla.studio/blog/mastodon-media-upload-limits/)
- Shell and tooling: [Tauri vs Electron 2026 (Better Stack)](https://betterstack.com/community/guides/scaling-nodejs/tauri-vs-electron-vs-deno-vs-electrobun/), [DEV: Tauri vs Electron trade-offs](https://dev.to/gethopp/tauri-vs-electron-performance-bundle-size-and-the-real-trade-offs-1el4)
- ffmpeg licensing: [FFmpeg legal](https://www.ffmpeg.org/legal.html), [FFmpeg LICENSE](https://ffmpeg.org/doxygen/8.0/md_LICENSE.html), [OpenH264 (Fedora)](https://fedoraproject.org/wiki/OpenH264), [OpenH264 (Wikipedia)](https://en.wikipedia.org/wiki/OpenH264)
