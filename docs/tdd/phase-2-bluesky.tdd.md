# Phase 2 (Bluesky end to end): TDD evidence

Branch `phase-2-bluesky`. Run with `/ecc:tdd-workflow Phase 2 Bluesky per docs/PROGRESS.md`.

## Source plan

`docs/PLAN.md` section 9 (Phase 2) and the "Next" section of `docs/PROGRESS.md`. Journeys
below were derived from those during this run. No `*.plan.md` file was used.

## User journeys

1. As a user, I connect my Bluesky account by entering my handle and approving in my own
   browser, so Fanout can post for me without ever seeing my password.
2. As a user, I choose a local video, write a post of up to 300 characters with optional
   alt text, and publish it to one or more Bluesky accounts.
3. As a user, I watch each post's progress, retry a failed one, and open a published post.
4. As a user, if Fanout quits mid-upload, the job resumes from its checkpoint on next launch
   and never creates a duplicate post.
5. As a user, I disconnect an account and every token for it is revoked (best effort) and
   deleted from the keychain.

## Interpretation and scope decisions

- PLAN.md put OAuth, media, adapters, and jobs under `src-tauri`; they live in
  `fanout-core` instead (no Tauri dependency, testable without a window).
- `atrium-oauth` 0.2.0 evaluated and rejected: pre-1.0, pulls `atrium-api` and
  `native-tls` by default, and its stores would need keychain adapters. OAuth, PAR, PKCE,
  and DPoP are hand-written against RFC 7636, RFC 9126, RFC 9449, and the AT Protocol
  OAuth profile.
- `reqwest` pinned to 0.12 with rustls (0.13 defaults to `aws-lc-rs`).
- The UI never passes a file path: `choose_video` opens the native dialog in Rust.
  Opener and dialog plugins are used from Rust only; no JS plugin permissions granted.

## RED/GREEN checkpoints

| Slice | RED commit | RED evidence | GREEN commit | GREEN evidence |
|---|---|---|---|---|
| A. OAuth primitives (PKCE, state, loopback, browser, DPoP) | `3420df9` | 37 failed, 2 passed | `761db89` | 39/39 passed on 3 consecutive runs; clippy clean |
| B. atproto OAuth client and DPoP HTTP sender | `6d31bff` | 29 failed | `0313512` | 67 oauth tests pass; core 137 |
| C. ffmpeg/ffprobe locate and probe | `fe8f562` | 14 failed (`FANOUT_FFMPEG_TEST=1`) | `9692c4d` | 14 passed incl. real libx264/AAC clip |
| D. Bluesky post, XRPC client, checkpointed publish | `438c313` | 27 failed, 1 passed | `b6dcd71` | 28 passed; core 179 |
| E. Connect/refresh, videos, jobs, runner, migration 0002 | `1c04577` | 28 failed, 180 passed | `91d50d5` | 209 passed incl. `Send` check; clippy clean |
| F1. App command logic (`src-tauri/src/publishing.rs`) | `9aedff6` | 12 failed on `todo!()` | `edc855c` | 12 passed; app crate 27 |
| F2. Command registration, capabilities, plugins | `8d9492f` | 2 failed (capability and handler checks) | `8f3951c` | 27 passed; workspace clippy clean |
| G. UI: IPC schemas, Accounts, Compose, Dashboard, nav | `89727e2` | 29 failed in 6 files | `0dd958e` | 63 passed; lint and typecheck clean |

No refactor-only commits; refactors were folded into GREEN commits with tests re-run.

## Test specification (key guarantees)

| # | What is guaranteed | Test | Type | Result |
|---|---|---|---|---|
| 1 | PKCE S256 matches RFC 7636 appendix B | `oauth::pkce::tests` | unit | PASS |
| 2 | Loopback listener binds 127.0.0.1 only, rejects wrong Host, path, method, and state; single use; times out; caps request size; bad-request budget | `oauth::loopback::tests` | integration | PASS |
| 3 | Callback parameters are never reflected in response pages; responses carry no-store and a `default-src 'none'` CSP | `oauth::loopback::tests::parameters_are_not_reflected_in_error_pages` | integration | PASS |
| 4 | Only `https://` authorization URLs without userinfo are opened | `oauth::browser::tests` | unit | PASS |
| 5 | DPoP proofs carry htm/htu/iat/jti/nonce/ath; nonce demands retried once per origin | `oauth::dpop::tests`, `oauth::http::tests` | unit/integration | PASS |
| 6 | Handle resolution is bidirectional; auth server metadata validated; `iss` checked before token request; token `sub`, `token_type`, and `atproto` scope validated | `oauth::atproto::tests` (wiremock) | integration | PASS |
| 7 | Refresh rotates tokens; refresh failure parks the account as needs_reauth, network failure is transient | `adapters::bluesky::auth::tests` | integration | PASS |
| 8 | Disconnect revokes best effort, then deletes every keychain entry and cancels open jobs | `adapters::bluesky::auth::tests`, `accounts::tests` | integration | PASS |
| 9 | Post text counted in graphemes (300), byte cap 3000, facets use UTF-8 byte offsets | `adapters::bluesky::post::tests` (incl. proptest) | unit/property | PASS |
| 10 | Publish checkpoints rkey, upload job id, blob, and uri; a resumed job reconciles via getRecord and never double-posts | `adapters::bluesky::publish::tests` | integration | PASS |
| 11 | HTTP errors normalize: 401 needs reauth, 429 rate limited with retry-after, 5xx transient, other 4xx validation | `adapters::bluesky::api::tests::errors_are_normalized` | unit | PASS |
| 12 | Job state machine rejects illegal transitions; claim is exclusive; interrupted jobs requeue on launch | `jobs::tests`, `publishing::tests::runner_ctx_requires_keychain_and_resume_requeues_interrupted` | unit/integration | PASS |
| 13 | Connect fails closed without a keychain, before any browser opens | `publishing::tests::connect_fails_closed_without_keychain_and_before_any_browser` | integration | PASS |
| 14 | Publish validates every target before creating any job | `publishing::tests::publish_now_validates_before_creating_jobs` | integration | PASS |
| 15 | Only `https://bsky.app/` post links can be opened | `publishing::tests::post_url_refuses_non_bluesky_links` | unit | PASS |
| 16 | Every command is in the capability allowlist and `generate_handler!`, and nothing else is | `tests::every_command_is_allowed_by_the_main_capability`, `tests::handler_registers_every_listed_command` | unit | PASS |
| 17 | IPC responses carrying unexpected fields (for example a token) are rejected | `ui/src/lib/ipc.publishing.test.ts` | unit | PASS |
| 18 | Compose counts graphemes and blocks posts over 300 | `ui/src/routes/ComposePage.test.tsx` | component | PASS |
| 19 | Accounts page connects, cancels, disconnects, and disables connect without a keychain | `ui/src/routes/AccountsPage.test.tsx` | component | PASS |
| 20 | Dashboard polls, retries failed jobs, and opens published posts | `ui/src/routes/DashboardPage.test.tsx` | component | PASS |

## Final validation (2026-12-10)

- `FANOUT_FFMPEG_TEST=1 cargo test --workspace`: 237 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean. `cargo fmt --all`: applied.
- `FANOUT_FFMPEG_TEST=1 cargo llvm-cov --workspace --summary-only`: **95.19% lines, 93.31% regions**.
  Per file all above 90% except `secrets.rs` 75.6% (keychain backend; covered by the gated
  real-keychain test), `src-tauri/src/commands.rs` 0% and `lib.rs` 35.7% (thin window glue).
- `npm run coverage`: **97.51% statements, 91.12% branches, 97.61% functions, 99.27% lines**.
- `npm run lint`, `npm run typecheck`, `npm run build`: clean.
- Smoke: production-mode binary launched under Xvfb with a throwaway keyring; Compose page
  rendered through permission-gated IPC (`list_videos`, `list_accounts`).

## Known gaps

- **No live Bluesky run.** Everything above runs against wiremock. Unverified against the
  real service: that `transition:generic` permits `getServiceAuth` for
  `app.bsky.video.uploadVideo`, the exact 409 `already_exists` body shape, and job status
  polling cadence. Needs the user's account (Phase 0 checklist).
- App password opt-in (PLAN.md section 13) not implemented.
- `app.bsky.video.getUploadLimits` pre-check not implemented; the daily quota surfaces as a
  rate-limit error at upload time.
- No concurrency cap on runners yet (`max_upload_concurrency` is not enforced).
- No UI E2E (tauri-driver); planned with the stub platform in Phase 3.
