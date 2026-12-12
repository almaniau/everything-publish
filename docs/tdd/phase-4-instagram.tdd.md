# Phase 4 rework TDD evidence: Instagram assisted posting, Facebook dropped

Source plan: the approved rework plan (2026-12-12), after the user asked to "make this simpler
to set up by removing Facebook ... and preferably not mess with Instagram settings". The user
chose **assisted posting** twice. Branch `phase-4-instagram`, cut from `phase-4-meta`, which
keeps the automatic Meta code (`docs/tdd/phase-4-meta.tdd.md`).

## Why Instagram cannot stay automatic (vendor-doc check, 2026-12-12)

| Question | Finding | Source |
|---|---|---|
| Can a personal Instagram account publish through the API? | No. Content publishing needs a Business or Creator account on every path | <https://developers.facebook.com/docs/instagram-platform/content-publishing> |
| Is there a path without a Facebook Page? | Yes, Instagram API with Instagram Login, but it takes only a public `video_url` | <https://developers.facebook.com/docs/instagram-platform/instagram-api-with-instagram-login> |
| Does local (resumable) upload work without Facebook Login? | No. `rupload.facebook.com` is documented for Facebook Login for Business apps only | <https://developers.facebook.com/docs/instagram-platform/content-publishing/resumable-uploads> |

A public `video_url` would need a cloud host, which the spec forbids ("No cloud relay"), so the
no-Facebook, no-account-change option is Assisted Manual (PLAN.md section 4).

## User journeys

1. As a creator on Windows, I add my Instagram account by typing my username, with no
   developer app, no Facebook Page, and no change to my account type.
2. As a creator, I publish once; Fanout checks my caption and video against Instagram's limits,
   posts the automatic platforms, and leaves Instagram waiting for me.
3. As a creator, one click copies my caption, opens instagram.com, and shows the video file, so
   posting takes a drag, a paste, and Share.
4. As a creator, I mark the post as posted (optionally with its link) so the Dashboard shows it
   done and Open post works.
5. As a creator, I no longer see Facebook anywhere, and removing Instagram contacts nobody.

## Checkpoints (RED, then GREEN)

| Slice | RED | GREEN | Evidence |
|---|---|---|---|
| 1 Core: manual Instagram, no Facebook, Meta API removed | c829e49 (compile-time: `add_manual`, `is_manual`, `is_offered`, `mark_posted`, `instagram::{validate, username, posted_url}` missing; `RunnerCtx` still had `meta`) | de78c56 | core 265, app 38, packaging 9, keychain 1, 0 failed; clippy clean on Linux and windows-gnu |
| 2 App: commands | 212734b (compile-time E0425: `add_manual_account`, `manual_post`, `mark_posted`, `runnable`) | e06ed8a | app 44 (6 new), core 265; clippy clean |
| 3 UI: Accounts, Compose, Dashboard, Settings | 6ab5b97 (`npm test`: 12 failed, 78 passed) | e512d46 | 90 passed; typecheck and lint clean |
| 4 Docs | n/a | this commit | `docs/setup/instagram.md`, INSTALL, PROGRESS, PLAN section 9, verification rows 7 to 11 |

## Deviations from the plan, recorded

- **Two handover commands instead of one.** The plan had `start_manual_post` return the caption.
  WebView2 refuses `navigator.clipboard.writeText` once the window loses focus, and opening the
  browser takes focus. So the UI calls `manual_caption` (returns `{caption}`), copies, and only
  then calls `start_manual_post` (opens instagram.com, reveals the file). A test asserts the
  copy happens before the open.
- **`mark_posted` reuses the state machine.** It claims the job (pending to processing) and then
  calls `mark_limited` with limitation and error code `manual`; no new transition and no
  migration (`limitation IN ('private_only','draft_inbox','manual')` already existed).
- **Facebook data stays parseable.** `PlatformId::FacebookPage` is kept for the DB CHECK
  constraints; `is_offered()` hides it from the catalog and refuses it in credentials and
  accounts.
- **Kept generic code.** `RedirectPort::Fixed` and `LoopbackHost` stay (LinkedIn and Mastodon).
- **Reveal failure is not fatal.** If Explorer cannot reveal the file, `start_manual_post` logs a
  warning and still succeeds; the browser open failing is an error.

## Test specification

| # | What is guaranteed | Test | Type | Result |
|---|---|---|---|---|
| 1 | Instagram is manual-only and needs no developer app or redirect | `platform::tests::instagram_is_assisted_manual_and_needs_no_developer_app` | unit | PASS |
| 2 | Facebook Pages are not offered (catalog, credentials, accounts) | `platform::tests::facebook_pages_are_no_longer_offered`, `credentials::tests::instagram_and_facebook_take_no_developer_credentials`, `api::tests::catalog_is_exposed` | unit | PASS |
| 3 | A manual account is saved with nothing in the keychain; only manual platforms take one | `accounts::tests::manual_accounts_are_saved_without_any_secret`, `only_manual_platforms_take_manual_accounts` | integration (SQLite) | PASS |
| 4 | Caption 2,200, 30 hashtags, 20 mentions, 3 s to 15 min, 300 MB | `adapters::instagram::tests::caption_and_video_limits` | unit | PASS |
| 5 | Usernames are trimmed, `@` stripped, `[A-Za-z0-9._]` up to 30 | `adapters::instagram::tests::usernames_are_trimmed_and_checked` | unit | PASS |
| 6 | A pasted link must be https `www.instagram.com` `/reel/` or `/p/`, no port; empty gives the profile | `adapters::instagram::tests::a_posted_link_must_be_an_instagram_post_or_reel` | unit | PASS |
| 7 | Bluesky, YouTube, and Instagram are publishable; only Instagram is manual | `registry::tests::bluesky_youtube_and_instagram_publish_others_do_not`, `instagram_is_posted_by_the_user` | unit | PASS |
| 8 | The runner leaves a manual job pending and sends no request | `runner::manual_jobs::an_instagram_job_waits_for_the_user_and_sends_nothing` | integration (wiremock) | PASS |
| 9 | Mark as posted records `limited`/`manual` once; a second time is a conflict | `jobs::tests::a_post_the_user_made_is_recorded_once_as_manual` | integration | PASS |
| 10 | `add_manual_account` validates the username and touches no keychain | `publishing::tests::instagram_is_added_by_username_with_nothing_in_the_keychain` | integration | PASS |
| 11 | Disconnecting Instagram contacts no server | `publishing::tests::removing_an_instagram_account_contacts_nobody` | integration | PASS |
| 12 | Handover returns caption, instagram.com, and the file | `publishing::tests::a_manual_post_hands_over_the_caption_the_file_and_instagram` | integration | PASS |
| 13 | Only waiting manual jobs can be handed over or marked posted | `publishing::tests::only_waiting_manual_jobs_can_be_handed_over_or_marked_posted` | integration | PASS |
| 14 | Mark as posted stores the reel link, or the profile when empty | `publishing::tests::marking_posted_records_the_reel_link_or_the_profile` | integration | PASS |
| 15 | Manual jobs are never spawned by Publish now or resumed on launch | `publishing::tests::manual_jobs_are_never_handed_to_the_runner` | integration | PASS |
| 16 | Every command is in the list, the handler, and the capability; `connect_meta` gone | `lib::tests::every_command_is_allowed_by_the_main_capability` | unit | PASS |
| 17 | Accounts adds Instagram by username, without the keychain | `AccountsPage.test.tsx` | component | PASS |
| 18 | Compose says Instagram is posted by you; no share to feed or Facebook | `ComposePage.test.tsx` | component | PASS |
| 19 | Post on Instagram copies the caption before opening; fallback box on clipboard refusal | `DashboardPage.test.tsx` | component | PASS |
| 20 | Mark as posted with and without a link; error keeps the form; "Posted by you" | `DashboardPage.test.tsx` | component | PASS |
| 21 | IPC responses parse with strict schemas (`ManualPostSchema`, `JobSchema`, null) | `ipc.publishing.test.ts` | unit | PASS |
| 22 | Settings offers no Meta app | `CredentialsPanel.test.tsx` | component | PASS |

## Final runs (on e512d46, before the docs commit)

| Command | Result |
|---|---|
| `npm run build` | built |
| `FANOUT_FFMPEG_TEST=1 cargo test --workspace --no-fail-fast` | core 265, app 44, packaging 9, keychain 1 passed; 0 failed |
| `cargo llvm-cov --workspace --summary-only` | 93.02% regions, 90.60% functions, 94.89% lines; `adapters/instagram.rs` and `registry.rs` 100% |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy --target x86_64-pc-windows-gnu -p fanout-core --all-targets -- -D warnings` | clean |
| `npm test` / `npm run coverage` | 90 passed; 97.82% statements, 93.26% branches, 98.98% lines |
| `npm run lint`, `npm run typecheck` | clean |

## Known gaps

- Instagram's limits for uploads on instagram.com itself (desktop) are unconfirmed; Fanout
  enforces the documented Reels API limits (verification row 9) [speculating that they match].
- No deep link to Instagram's Create dialog; Fanout opens the home page and the steps say to
  click Create (+).
- Clipboard behavior in WebView2 is covered by a unit test with a stub; the live check is the
  user's Windows run.
- Fanout cannot confirm the user actually posted; Mark as posted is the user's word.
