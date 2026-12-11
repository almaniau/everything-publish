# Phase 4 TDD evidence: Meta (Instagram Reels + Facebook Page)

Source plan: the approved Phase 4 plan (2026-12-11), following PLAN.md section 9 "Roadmap
rework". Branch `phase-4-meta`, cut from `phase-3-youtube`.

## User journeys

1. As a creator on Windows, I connect my Facebook Pages and the Instagram account linked to each
   with one "Connect Meta" sign-in, using my own Meta app, so no shared secret ships in the app
   and tokens stay in Credential Manager.
2. As a creator, I publish one vertical clip to Instagram (as a Reel) and my Facebook Page in one
   action, each checked against its own rules before any upload.
3. As a creator, I see before publishing whether Facebook will post a Reel or a Page video, and
   I can keep an Instagram reel out of my profile grid.
4. As a creator, a crash mid-post never posts twice, and a used-up Instagram daily limit stops
   before anything is uploaded.
5. As a creator, when Meta ends Fanout's access, the account shows "Reconnect needed".

## Step 0: vendor-doc check (2026-12-11, web search of Meta's docs; no live run yet)

| Question | Finding | Status |
|---|---|---|
| Graph API version | v26.0 (released 2026-07-29); v24.0 expires 2026-10-06. `GRAPH_VERSION = "v26.0"` | docs |
| PKCE on Facebook Login | Supported (S256) in the code flow; Fanout sends PKCE and `state`, and still sends the App Secret in the token exchange | docs |
| Loopback redirect | Development mode allows `localhost` redirects. Fanout registers `http://localhost:53682/callback`, binds the listener to 127.0.0.1 only, and checks `Host: localhost:<port>` | docs, live pending |
| IG Reels resumable upload | `/{ig-id}/media` (`media_type=REELS`, `upload_type=resumable`), `rupload.facebook.com/ig-api-upload/<v>/{container}`, poll `status_code`, `media_publish`. Documented for Facebook Login for Business apps | docs, live pending |
| FB Page Reels / video | `/{page}/video_reels` (or `/{page}/videos`) `upload_phase=start`, rupload `video-upload/<v>/{video_id}`, `upload_phase=finish`. Reels: 30 per Page per 24 h via API | docs, live pending |
| IG limits | `content_publishing_limit` is read live before every post; 50 documented, 100 reported | docs, live pending |

## Checkpoints (RED, then GREEN)

| Slice | RED | GREEN | Evidence |
|---|---|---|---|
| A: Meta sign-in, localhost loopback, Graph errors | aba1e94 (core 253 passed, 13 failed) | a402d5c | core 266, app 38, packaging 9, keychain 1; clippy clean |
| B+C: Instagram Reels and Facebook Page publishing | 490d951 (`meta` 22 passed, 15 failed) | ed7cfb3 | core 281; clippy clean on Linux and windows-gnu |
| D core: registry and runner dispatch | 21ebaee (core 278 passed, 8 failed) | ae95152 | core 286; clippy clean on Linux and windows-gnu |
| D app: `connect_meta`, Meta disconnect, `share_to_feed` | 74a0fb4 (compile-time: E0425, E0609, E0560) | f6159e8 | app 44 (6 new) |
| D UI: Accounts, Compose, Settings | 95145ce (15 failed, 75 passed) | 37abdf5 | 90 passed |

## Deviations from the plan, recorded

- **Upload resume.** The plan said "resume from the offset Meta reports". Fanout reuses the saved
  container or video session but re-sends the file from offset 0. Meta's resumable endpoints
  accept a restart, the clips are short, and it avoids trusting a reported offset that the docs
  describe inconsistently. A long Page video interrupted near the end uploads again in full.
- **One credential.** The Meta app is stored once under `facebook_page`; Instagram accounts
  reference it (`PlatformId::credential_platform`). Creating an Instagram credential is refused.
- **Reconciled Instagram link.** If a crash happens after `media_publish` but before the media id
  is saved, the container reads `PUBLISHED` and Fanout records the profile URL, because the
  media id cannot be recovered from the container. Never posted twice.
- **Page video finish parameters** (`published=true` plus `title`) follow the docs but are
  unconfirmed until a live run [speculating].
- **Rate limits** fail the job with Meta's message; automatic retry waits for the Phase 8
  scheduler, as with YouTube quota.

## Test specification

| # | What is guaranteed | Test | Type | Result |
|---|---|---|---|---|
| 1 | Instagram signs in only through the Meta credential | `platform::instagram_signs_in_through_the_meta_credential`, `credentials::instagram_uses_the_meta_credential_not_its_own`, `accounts::instagram_accounts_use_the_meta_credential` | unit | PASS |
| 2 | A `localhost` redirect accepts only the `localhost:<port>` Host; the listener stays on 127.0.0.1 | `loopback::localhost_redirects_accept_only_the_localhost_host` | integration | PASS |
| 3 | `authorize` uses the provider's fixed port and host | `oauth2::authorize_uses_the_providers_fixed_port_and_localhost` | integration | PASS |
| 4 | Meta error objects map to actionable errors (bad app ID or secret, expired code) | `oauth2::meta_style_error_objects_map_to_actionable_errors` | unit | PASS |
| 5 | Provider: fixed `localhost:53682` redirect, five least-privilege scopes | `meta::provider_uses_the_fixed_localhost_redirect_and_page_scopes` | unit | PASS |
| 6 | Graph errors map to reauth, quota, rate limit, validation, transient | `meta::graph_errors_map_to_retry_decisions` | unit | PASS |
| 7 | Connect: long-lived token exchange, Pages and linked Instagram discovered, PKCE S256 sent | `meta::auth::connect_trades_for_a_long_lived_token_and_finds_pages_and_instagram` | integration (wiremock) | PASS |
| 8 | No Page granted is an actionable error | `meta::auth::no_granted_page_is_an_actionable_error` | integration | PASS |
| 9 | Page and Instagram accounts share one credential; tokens only in the keychain | `meta::auth::save_creates_page_and_instagram_accounts_on_one_credential` | integration | PASS |
| 10 | Disconnect revokes at Meta only when the last Meta account goes | `meta::auth::disconnect_revokes_only_when_the_last_meta_account_goes`, `publishing::disconnecting_the_last_meta_account_revokes_fanouts_access` | integration | PASS |
| 11 | Instagram: container, upload, processing, publish, permalink | `meta::instagram::publishes_a_reel_after_upload_and_processing` | integration | PASS |
| 12 | Instagram: no re-upload of an uploaded container; no second post after a crash | `an_uploaded_container_is_not_uploaded_again`, `a_crash_after_publishing_is_not_posted_twice` | integration | PASS |
| 13 | Instagram: processing errors carry Meta's reason; used-up daily limit stops before a container | `processing_errors_are_reported_with_metas_reason`, `a_used_up_daily_limit_stops_before_creating_a_container` | integration | PASS |
| 14 | Instagram: caption 2,200 chars, 30 hashtags, 20 mentions, 3 s to 15 min, 300 MB | `meta::instagram::caption_and_video_limits` | unit | PASS |
| 15 | Facebook: vertical 9:16, 3 to 90 s goes up as a Reel; others as a Page video with title | `meta::facebook::a_vertical_clip_goes_up_as_a_page_reel`, `other_clips_go_up_as_a_page_video_with_a_title`, `reels_are_vertical_9_16_and_3_to_90_seconds` | integration, unit | PASS |
| 16 | Facebook: a resumed session is not finished twice, and keeps its saved kind | `a_resumed_upload_that_already_published_is_not_finished_twice`, `a_resumed_upload_not_yet_published_is_finished_with_the_saved_kind`, `a_finished_job_returns_without_network` | integration | PASS |
| 17 | Registry: Instagram and Facebook publish, validate by their own rules, open links only on their hosts | `registry::*` | unit | PASS |
| 18 | Runner: Instagram permalink, share-to-feed off, Facebook Reel link | `runner::meta_jobs::*` | integration | PASS |
| 19 | Runner: a missing Page token asks to reconnect without network; a rejected token parks the account | `a_missing_page_token_asks_to_reconnect_without_network`, `an_expired_page_token_parks_the_account` | integration | PASS |
| 20 | `connect_meta` fails closed without a keychain and checks the app before any browser opens | `publishing::connect_meta_fails_closed_without_keychain_and_before_any_browser`, `connect_meta_needs_the_saved_meta_app` | unit | PASS |
| 21 | `connect_meta` saves every Page and its Instagram account; Page token in the keychain | `publishing::connect_meta_saves_each_page_and_its_instagram_account` | integration | PASS |
| 22 | `share_to_feed` is stored on the job; `runner_ctx` uses the app's Meta endpoints | `publishing::publish_now_stores_the_instagram_share_to_feed_choice`, `runner_ctx_uses_the_apps_meta_endpoints` | unit | PASS |
| 23 | Every command, including `connect_meta`, is allowed by the capability | `tests::every_command_is_allowed_by_the_main_capability` | unit | PASS |
| 24 | IPC: `connectMeta` parses a strict array and rejects leaked fields | `ipc.publishing.test.ts` | UI | PASS |
| 25 | Accounts: Connect Meta, or Settings link with the localhost redirect; Instagram card explains the Page link; Pages listed by name | `AccountsPage.test.tsx` (3 new) | UI | PASS |
| 26 | Compose: share to feed on by default; caption and hashtag limits block publishing; Reel-or-video hint | `ComposePage.test.tsx` (3 new) | UI | PASS |
| 27 | Settings: Meta app labeled for Facebook and Instagram, App ID and secret, localhost redirect; no separate Instagram entry | `CredentialsPanel.test.tsx` (2 new) | UI | PASS |

## Final runs

- `FANOUT_FFMPEG_TEST=1 cargo test --workspace --no-fail-fast`: app 44, packaging 9, core 286,
  keychain 1; 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
  `cargo clippy --target x86_64-pc-windows-gnu -p fanout-core --all-targets -- -D warnings`: clean.
- `cargo llvm-cov --workspace`: 95.13% lines, 93.30% regions, 90.14% functions. New files:
  meta/auth 94.29%, meta/facebook 98.12%, meta/instagram 95.37%, meta/mod 93.16%,
  registry 100%, runner 98.23%, publishing 95.74% lines.
- `npm run coverage`: 90 passed; 98.13% statements, 93.79% branches, 99.45% lines.
  `npm run typecheck`, `npm run lint`, `npm run build`: clean.

## Known gaps

- No live Meta run yet. It settles verification rows 7 to 11: the localhost redirect under
  strict mode, rupload for Reels on the Facebook Login for Business path, the Reels size cap,
  the 50 vs 100 daily limit, and the Page video finish parameters.
- Whether Facebook Login for Business accepts the `scope` parameter or requires a login
  configuration (`config_id`) is unconfirmed [speculating]. If the live run shows "invalid
  scopes", Fanout needs a configuration ID field.
- Instagram thumbnails (`thumb_offset`, cover image) and collaborators are not sent yet.
- The Facebook hint in Compose uses stored width and height; the core's check is rotation-aware.
- Re-upload restarts from byte 0 on resume (see Deviations).
