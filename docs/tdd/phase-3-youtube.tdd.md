# Phase 3 TDD evidence: platform framework + YouTube (Shorts)

Source plan: the approved Phase 3 plan (roadmap rework, 2026-12-11), now PLAN.md section 9
"Roadmap rework". Branch `phase-3-youtube`, cut from `phase-2w-windows`.

## User journeys

1. As a creator on Windows, I connect my YouTube channel with my own Google OAuth client, so no
   shared secret ships in the app and tokens stay in Credential Manager.
2. As a creator, I publish one vertical clip to Bluesky and YouTube in one action, each checked
   against its own rules before any upload starts.
3. As a creator, I see whether my clip will be a YouTube Short before I publish.
4. As a creator, if Google keeps a public upload private, Fanout says "Published with limits"
   and explains why, never "Published".
5. As a creator, a long upload survives a crash or an expired token and resumes where YouTube
   confirmed, without uploading twice.
6. As a creator, when the daily YouTube quota is used up, I am told when it resets.

## Checkpoints (RED, then GREEN)

| Slice | RED | GREEN | Evidence |
|---|---|---|---|
| B: generic OAuth2 + PKCE | 4de6a75 | 0e31131 | `cargo test -p fanout-core oauth2`: 8 passed |
| C: YouTube adapter (auth, metadata, resumable upload) | b1499ea | c5199f5 | `cargo test -p fanout-core youtube`: 24 passed; workspace app 29, core 242 |
| A: registry, `limited` status, runner dispatch | a6b6db4 (core 243 passed, 9 failed) | 6170189 | core 252, app 29, packaging 9, keychain 1, 0 failed |
| D: app commands | 4ebc604 (app 30 passed, 8 failed) | 64430b4 | app 38 passed |
| D: UI | 5bf4b70 (17 failed, 61 passed) | 53eddc6 | 78 passed |

Deviation from the plan, recorded: instead of one generic `connect_account(platform, input)`
command, each platform gets a typed command (`connect_youtube(credential_id)` next to
`connect_bluesky(handle)`). Typed inputs keep `deny_unknown_fields`-style strictness and
per-command capability entries; Meta and TikTok will follow the same pattern. The plan's
`PlatformAdapter` trait was trimmed to a registry of functions (`can_publish`, `validate`,
`post_hosts`) plus a `match` in the runner; a trait object buys nothing with two adapters
whose publish signatures differ.

## Test specification

| # | What is guaranteed | Test | Type | Result |
|---|---|---|---|---|
| 1 | Authorization URL carries PKCE S256, state, scopes, never the secret | `oauth2::authorization_url_carries_pkce_state_scopes_and_no_secret` | unit | PASS |
| 2 | Full browser + loopback round trip exchanges the code with the verifier | `oauth2::authorize_round_trips_through_the_browser_and_loopback` | integration (wiremock) | PASS |
| 3 | `invalid_grant` and `invalid_client` map to actionable errors | `oauth2::token_errors_map_to_actionable_auth_errors` | unit | PASS |
| 4 | Tokens never appear in `Debug` output | `oauth2::tokens_never_show_in_debug_output` | unit | PASS |
| 5 | Connect saves the channel; tokens only in the keychain | `youtube::auth::connect_saves_the_channel_and_keeps_tokens_in_the_keychain` | integration | PASS |
| 6 | A revoked grant marks the account Reconnect needed | `youtube::auth::a_revoked_grant_parks_the_account` | integration | PASS |
| 7 | Disconnect revokes at Google, then deletes secrets even if revocation fails | `youtube::auth::disconnect_revokes_and_removes_secrets_even_if_revocation_fails` | integration | PASS |
| 8 | Title, description bytes, privacy, made-for-kids are required and bounded | `youtube::metadata::*` (7) | unit | PASS |
| 9 | Shorts: vertical or square, at most 3 minutes, rotation-aware | `youtube::metadata::shorts_are_vertical_or_square_and_at_most_three_minutes` | unit | PASS |
| 10 | Session URI is saved before any bytes; chunks are 256 KiB multiples | `youtube::upload::uploads_in_chunks_after_persisting_the_session` | integration | PASS |
| 11 | Resume from the offset YouTube confirms; a finished session is not re-uploaded | `youtube::upload::resumes_from_the_offset_youtube_confirms`, `a_session_that_already_finished_is_not_uploaded_again` | integration | PASS |
| 12 | A session URI on another host is refused | `youtube::upload::a_session_uri_on_another_host_is_refused` | unit | PASS |
| 13 | Quota, reauth, rate limit, validation, transient errors map correctly | `youtube::upload::errors_map_to_retry_decisions` | unit | PASS |
| 14 | Each platform is validated by its own rules (301 chars fails Bluesky only) | `registry::each_platform_applies_its_own_rules`, `publishing::publish_now_checks_each_platform_against_its_own_rules` | unit | PASS |
| 15 | Runner: Short published with `/shorts/` link; forced private becomes `limited(private_only)` | `runner::youtube_jobs::*` (6) | integration | PASS |
| 16 | Runner: a 401 refreshes once and resumes; missing title fails before any network call | `runner::youtube_jobs::a_rejected_token_is_refreshed_once_then_the_upload_resumes`, `missing_title_fails_before_any_network_call` | integration | PASS |
| 17 | `connect_youtube` fails closed without a keychain and before any browser opens | `publishing::connect_youtube_fails_closed_without_keychain_and_before_any_browser` | unit | PASS |
| 18 | Open post opens only https links on the job platform's own host | `publishing::post_url_opens_youtube_links_only_for_youtube_jobs` | unit | PASS |
| 19 | Every command is registered and allowed by the capability | `tests::every_command_is_allowed_by_the_main_capability` | unit | PASS |
| 20 | Accounts: Connect YouTube with the saved client, or a link to Settings | `AccountsPage.test.tsx` (4 new) | UI | PASS |
| 21 | Compose: YouTube fields only for YouTube targets; no default privacy or made-for-kids; Shorts hint; 100-char title | `ComposePage.test.tsx` (5 new) | UI | PASS |
| 22 | Dashboard: limited posts explained with Open post | `DashboardPage.test.tsx` (2 new) | UI | PASS |
| 23 | IPC rejects unexpected fields; `connect_youtube` sends `credentialId` | `ipc.publishing.test.ts` | UI | PASS |

## Final runs

- `FANOUT_FFMPEG_TEST=1 cargo test --workspace --no-fail-fast`: app 38, packaging 9, core 252,
  keychain 1; 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
  `cargo clippy --target x86_64-pc-windows-gnu -p fanout-core --all-targets -- -D warnings`: clean.
- `cargo llvm-cov --workspace`: 94.92% lines, 92.95% regions, 90.62% functions.
  New files: registry 100%, youtube/mod 100%, metadata 100%, upload 96.10%, auth 93.60%,
  oauth2 97.65%, runner 97.40%, publishing 94.75% lines.
- `npx vitest run --coverage`: 78 passed; 99.38% lines, 97.91% statements, 93.13% branches.
  `npm run typecheck`, `npm run lint`, `npm run build`: clean.

## Known gaps

- No live YouTube run yet. Open questions it settles: whether uploads from an unaudited project
  are locked private (Google's own pages disagree, so both outcomes are handled), and the real
  quota bucket per upload.
- The UI Shorts hint uses stored width and height; the core's check is rotation-aware. A
  rotated phone clip could show the wrong hint while publishing correctly.
- Quota exhaustion fails the job with the reset time; automatic rescheduling waits for the
  Phase 8 scheduler. `quota_ledger` is not written yet.
- Custom thumbnails and tags are not sent yet (Phase 6 media pipeline adds the cover picker).
