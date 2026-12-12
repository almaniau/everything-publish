# Phase 0 verification checklist

Each row is a claim from PLAN.md section 4 that was **likely** or **speculating**
when researched on 2026-12-10. Vendor doc hosts were blocked in the planning
session, so these need a hands-on check with real developer apps and test
accounts. Record the result, the date, and a link to the primary source, then
update `crates/fanout-core/src/catalog.rs` and PLAN.md section 4.

| # | Platform | Claim to verify | How | Result | Date | Source |
|---|---|---|---|---|---|---|
| 1 | YouTube | Uploads from an unverified project are no longer forced private (revision history entry 2026-11-02) | Upload with `privacyStatus=public` from a fresh unverified project; read `status.privacyStatus` in the response | | | |
| 2 | YouTube | `videos.insert` has its own bucket, default 100 uploads/day/project (since 2026-06-01) | Cloud console quotas page for the project | | | |
| 3 | YouTube | Desktop OAuth client in "In production" (unverified) issues refresh tokens that outlive 7 days | Authorize, wait 8 days, refresh | | | |
| 4 | TikTok | Unaudited Direct Post is forced `SELF_ONLY`, needs a private account, max 5 users/24h | Sandbox app, direct post with a public account (expect `unaudited_client_can_only_post_to_private_accounts`) | | | |
| 5 | TikTok | Inbox upload (`video.upload`) works unaudited and is not private-forced | Inbox upload, finish in app (Fanout Phase 5 is built on this; sandbox app first, see `docs/setup/tiktok.md` A3) | | | |
| 6 | TikTok | Desktop Login Kit accepts `http://127.0.0.1:*/callback/` and a hex-encoded SHA-256 PKCE challenge | Connect flow (Fanout registers `http://127.0.0.1:*/callback`, no trailing slash) | | | |
| 7 | Meta | Development-mode `localhost` redirect is auto-allowed, and which ports match under strict mode | Connect with fixed port 53682 | Not needed: Instagram uses assisted posting and Facebook was dropped (Meta API code kept on branch `phase-4-meta`) | 2026-12-12 | <https://developers.facebook.com/docs/facebook-login/security>, <https://developers.facebook.com/docs/facebook-login/guides/advanced/manual-flow> |
| 8 | Instagram | Resumable upload to `rupload.facebook.com` works for REELS on the Facebook Login path; whether the Instagram Login path supports it | Upload a local file both ways | Not needed: Instagram uses assisted posting and Facebook was dropped (Meta API code kept on branch `phase-4-meta`) | 2026-12-12 | <https://developers.facebook.com/docs/instagram-platform/content-publishing/resumable-uploads> |
| 9 | Instagram | Reels max file size (100 MB vs 300 MB vs 1 GB) and duration; `thumb_offset` works for local uploads | Upload test files at the boundaries | Fanout enforces 3 s to 15 min and 300 MB. With assisted posting the upload goes through instagram.com, whose own desktop limits are unconfirmed. Live: pending | 2026-12-12 | <https://developers.facebook.com/docs/instagram-platform/reference/instagram-media> |
| 10 | Instagram | `content_publishing_limit` quota_total (50 vs 100) | GET the endpoint | Not needed: Instagram uses assisted posting and Facebook was dropped (Meta API code kept on branch `phase-4-meta`) | 2026-12-12 | <https://developers.facebook.com/docs/instagram-platform/content-publishing> |
| 11 | Facebook Page | Page video publish works for role-holders without App Review | Post to own test Page | Not needed: Instagram uses assisted posting and Facebook was dropped (Meta API code kept on branch `phase-4-meta`) | 2026-12-12 | <https://developers.facebook.com/docs/video-api/guides/reels-publishing>, <https://developers.facebook.com/docs/graph-api/reference/page/videos/> |
| 12 | LinkedIn | `/rest/videos` + `/rest/posts` work with self-serve `w_member_social`, else legacy `/v2/assets` + `/v2/ugcPosts` | Post a video to a personal profile | | | |
| 13 | LinkedIn | No PKCE and no refresh token for self-serve apps; `http://127.0.0.1:<port>` accepted as a redirect | Connect flow | | | |
| 14 | Bluesky | Loopback client (`client_id=http://localhost`, redirect on `127.0.0.1`) works against bsky.social; session lifetime is 2 weeks | Connect, refresh after 13 and 15 days | | | |
| 15 | Bluesky | 10 min / 300 MB limits and any daily video cap | Upload at boundaries | | | |
| 16 | Mastodon | PKCE support (4.3+) and loopback redirect registration via `POST /api/v1/apps` | Register and connect on mastodon.social | | | |
| 17 | X | No free write tier for new developers; per-post price | developer.x.com pricing page | | | |
