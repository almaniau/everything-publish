# TDD evidence: one-click YouTube connect (built-in Google sign-in)

Source: the user's request on 2026-12-12: Fanout has one user who "might not be too good at
technology"; simplify the YouTube setup. Journeys derived during this run. Branch
`phase-4-simple-youtube`, cut from `phase-4-instagram`.

## Decision

The person using Fanout should not touch Google Cloud. The builder creates one Google Desktop
OAuth client once and stores it as two GitHub Actions secrets; the windows-installer build
compiles it in (`option_env!`). The user then clicks Connect YouTube and signs in.

This relaxes the original spec rule "bring your own credentials, no shared secret in the
binary" for YouTube only. Justification: Google documents that installed-app client secrets are
not confidential; PKCE, the 127.0.0.1 loopback, keychain token storage, and revoke on disconnect
are unchanged. Keeping the values in GitHub secrets (not the public repository) only protects
the project's daily upload quota. Without the secrets, the app behaves exactly as before.

## User journeys

1. As the non-technical user, I click Connect YouTube, sign in with Google, and my channel is
   connected, with no Settings page and no Google Cloud console.
2. As the user, the card tells me exactly what to click when Google says it has not verified
   the app.
3. As the builder, my own Google client in Settings still wins over the built-in one.
4. As the user, a copy built without the secrets tells me sign-in is not built in and opens no
   browser.

## Checkpoints (RED, then GREEN)

| Slice | RED | GREEN | Evidence |
|---|---|---|---|
| App: built-in client, `youtube_setup`, optional client on connect | 0044389 (compile-time: E0425 `youtube_client`/`youtube_setup`, E0432/E0433 `BuiltinClient`, E0609 `google_client`, E0308 `connect_youtube` arg) | 73b4e7a | `cargo test -p fanout-app --lib`: 50 passed (6 new); clippy clean |
| UI: one-click card, ipc | 2e720a0 (`npm test`: 2 failed, 90 passed; `api.youtubeSetup is not a function`, card text missing) | ec71fad | 92 passed; typecheck and lint clean |
| Docs and workflow | n/a | this commit and 73b4e7a (workflow env) | `docs/setup/youtube.md` Part A/B, INSTALL, PROGRESS |

## Test specification

| # | What is guaranteed | Test | Type | Result |
|---|---|---|---|---|
| 1 | A built-in client needs both parts, trimmed, and never prints its secret | `state::tests::a_built_in_client_needs_both_parts_and_never_prints_its_secret` | unit | PASS |
| 2 | The built-in client is saved once, secret in the keychain | `publishing::tests::the_built_in_google_client_is_saved_once_with_its_secret_in_the_keychain` | integration | PASS |
| 3 | Your own client, or a chosen one, is used before the built-in one | `publishing::tests::your_own_google_client_is_used_before_the_built_in_one` | integration | PASS |
| 4 | Fails closed without the keychain | `publishing::tests::the_built_in_client_fails_closed_without_the_keychain` | integration | PASS |
| 5 | `youtube_setup` reports whether sign-in is built in | `publishing::tests::youtube_setup_says_whether_sign_in_is_built_in` | unit | PASS |
| 6 | No client at all: NotFound pointing to Settings, no browser opened | `publishing::tests::without_any_google_client_connect_youtube_points_to_settings_and_opens_nothing` | integration | PASS |
| 7 | The full Google sign-in with a chosen client still works | `publishing::tests::connect_youtube_signs_in_and_saves_the_channel` | integration (wiremock) | PASS |
| 8 | `youtube_setup` is in the command list, handler, and capability | `lib::tests::every_command_is_allowed_by_the_main_capability` | unit | PASS |
| 9 | `connectYoutube(null)` and strict `youtubeSetup` parsing | `ipc.publishing.test.ts` | unit | PASS |
| 10 | Built-in: one-click button, Google warning steps, no OAuth jargon, sends `null` | `AccountsPage.test.tsx` | component | PASS |
| 11 | Not built in and no client: Settings hint as before | `AccountsPage.test.tsx` | component | PASS |

## Final runs

| Command | Result |
|---|---|
| `npm run build`; `FANOUT_FFMPEG_TEST=1 cargo test --workspace` | core 265, app 50, packaging 9, keychain 1 passed; 0 failed |
| `cargo llvm-cov --workspace --summary-only` | 93.07% regions, 94.91% lines; `state.rs` 97.59%, `publishing.rs` 95.83% lines |
| `cargo clippy --workspace --all-targets -- -D warnings`; windows-gnu clippy; `cargo fmt --check` | clean |
| `npm test`; `npm run coverage` | 92 passed; 97.86% statements, 93.42% branches, 99% lines |
| `npm run typecheck`, `npm run lint` | clean |

## Known gaps

- The built-in path is only live once the builder adds the two GitHub secrets (setup guide
  Part A). Until then the installer shows the Settings hint as before.
- Google's "hasn't verified this app" screen stays unless the project passes Google's app
  verification (privacy policy and home page needed); not needed for one user.
- An unverified "In production" project is capped at 100 users and shares one daily upload
  quota (about 100 uploads/day, verification row 2) [likely; not live-checked].
- If the user deletes the built-in credential in Settings, the next Connect YouTube recreates it.
