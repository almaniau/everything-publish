# TDD evidence: Phase 5, TikTok (drafts to the TikTok inbox, one-click connect)

Source: the approved Phase 5 plan (2026-12-12), from PLAN.md section 9 row 5 and the user's
"lets start on tiktok". Branch `phase-5-tiktok`, cut from `phase-4-simple-youtube`.

## Decisions

- **Drafts only.** Fanout uploads to the user's TikTok inbox (`video.upload`). The user finishes
  the post in the TikTok app, where it can be public. Direct Post is skipped: unaudited it is
  forced private and needs a private account.
- **One-click connect** with a built-in client (`FANOUT_TIKTOK_CLIENT_KEY` /
  `FANOUT_TIKTOK_CLIENT_SECRET` GitHub secrets), like YouTube. A client in Settings wins.
- **Copy caption.** The inbox upload takes no caption, so the Dashboard copies it for pasting.

Vendor facts came from search excerpts (developers.tiktok.com is unreachable from the build
session) and are still unverified live: `docs/verification-2026-12.md` rows 4 to 6.

## User journeys

1. As the user, I click Connect TikTok, sign in, and my account is connected with no setup.
2. As the user, I tick TikTok in Compose, publish, and the video arrives as a draft in my TikTok
   app; the Dashboard tells me to finish on my phone and copies the caption.
3. As the user, if too many drafts are waiting, the job fails with what to do in the TikTok app.
4. As the user, an expired sign-in is refreshed once; a crash after the upload never sends a
   second draft.
5. As the builder, my own TikTok client in Settings is used before the built-in one; without
   either, Connect TikTok sends me to Settings and opens nothing.

## Checkpoints (RED, then GREEN)

| Slice | RED | GREEN | Evidence |
|---|---|---|---|
| OAuth dialect and TikTok auth | 525bbee (compile-time: missing `Dialect`, `revoke_with_client`, `adapters::tiktok`) | 1669ca1 | `cargo test --workspace`: core 277 (12 new); clippy Linux and windows-gnu clean |
| Upload, status, registry, runner | b4a548a (compile-time: E0405/E0422/E0425/E0433 for `upload`, `metadata`, `RunnerCtx.tiktok`) | 603e00c | core 291, app 50; clippy Linux and windows-gnu clean |
| App: built-in client, `connect_tiktok`, `sign_in_setup`, disconnect | fe6bddf (compile-time: E0425 `client_for`/`connect_tiktok`/`sign_in_setup`, E0609 `tiktok_client`) | 96957d5 | app 58; clippy clean |
| UI and caption handover | b5aebbc (`npm test`: 24 failed, 75 passed; app: E0425 `caption`) | d42538e | UI 99 passed, 98.82% lines; app 59; lint, typecheck clean |
| Docs | n/a | this commit | `docs/setup/tiktok.md`, privacy, INSTALL, PLAN, PROGRESS |

## Test specification

| # | What is guaranteed | Test | Type | Result |
|---|---|---|---|---|
| 1 | Authorize URL uses `client_key`, comma scopes, and a hex SHA-256 PKCE challenge | `oauth2::tiktok_authorization_url_uses_client_key_comma_scopes_and_hex_pkce` | unit | PASS |
| 2 | Token requests send `client_key`; an `error` in a 200 body is an error | `oauth2::tiktok_token_requests_send_the_client_key_and_errors_in_a_200_body_count` | wiremock | PASS |
| 3 | Revoke sends key, secret, and token | `oauth2::tiktok_revocation_sends_the_client_key_and_secret` | wiremock | PASS |
| 4 | Connect refuses when `video.upload` was not granted; user info becomes the account; rotated refresh tokens are stored; disconnect revokes | `adapters::tiktok::auth::tests::*` (9) | wiremock | PASS |
| 5 | Chunk plan follows TikTok's rules (whole file under 5 MB, floor division, 64 MB cap, empty and over 4 GB refused) | `upload::tests::chunk_plans_follow_tiktoks_rules`, `chunk_ranges_cover_the_file_exactly` | unit | PASS |
| 6 | Init body, Content-Range PUTs without an auth header, checkpoint before bytes, progress to 100 | `upload::tests` happy path | wiremock | PASS |
| 7 | A finished upload resumes with a status check only; an interrupted one starts over | `upload::tests` resume tests | wiremock | PASS |
| 8 | An upload URL off `*.tiktokapis.com` is refused before any PUT | `upload::tests` evil host | wiremock | PASS |
| 9 | Pending-draft limit, reauth, rate limit, invalid params, and 5xx map to the right retry decision | `upload::tests::errors_map_to_clear_retry_decisions` | unit | PASS |
| 10 | Video over 10 minutes or 4 GB, caption over 2,200 UTF-16 units, or no video stream is refused | `adapters::tiktok::metadata::tests`, `registry::tests` | unit | PASS |
| 11 | Runner marks TikTok jobs `limited/draft_inbox`, fails the draft limit with a hint, refreshes once on a rejected token | `runner::tiktok_jobs::*` | wiremock | PASS |
| 12 | Built-in TikTok client saved once, kept apart from Google; own client wins; fail closed without keychain | `publishing::tests::the_built_in_tiktok_client_*`, `your_own_tiktok_client_*`, `connect_tiktok_fails_closed_*` | unit | PASS |
| 13 | Without a client, Connect TikTok points to Settings and opens no browser | `without_any_tiktok_client_connect_tiktok_points_to_settings_and_opens_nothing` | unit | PASS |
| 14 | Connect with the built-in client saves the account and refresh token; disconnect revokes | `connect_tiktok_signs_in_with_the_built_in_client_*`, `disconnect_revokes_tiktok_tokens` | wiremock | PASS |
| 15 | Caption handover works for TikTok drafts and waiting Instagram posts only | `a_tiktok_draft_hands_over_its_caption_but_other_automatic_posts_do_not` | unit | PASS |
| 16 | Commands are listed, registered, and allowed | `lib::tests::*` | unit | PASS |
| 17 | IPC schemas are strict; TikTok is publishable, not manual | `ipc.publishing.test.ts` | unit | PASS |
| 18 | Accounts: one-click card, own client, Settings fallback | `AccountsPage.test.tsx` TikTok tests | component | PASS |
| 19 | Compose: draft note, 2,200 counter blocks publish | `ComposePage.test.tsx` TikTok test | component | PASS |
| 20 | Dashboard: "Draft in your TikTok app", phone hint, Copy caption (clipboard or manual box), no Open post | `DashboardPage.test.tsx` TikTok tests | component | PASS |

## Coverage

- `FANOUT_FFMPEG_TEST=1 cargo llvm-cov --workspace --summary-only`: 95.65% lines, 93.93% regions.
- `npm run coverage`: 98.82% lines, 94.11% branches.

## Known gaps

- No live TikTok run: sandbox inbox upload, the desktop wildcard redirect, and hex PKCE are
  from documentation excerpts (verification rows 5 and 6).
- Whether the inbox endpoint accepts a caption is unconfirmed; Fanout assumes it does not.
- Status polling uses the Bluesky `PollPolicy`; a draft that takes longer than its window ends
  Transient and is retried, which only re-checks status.
