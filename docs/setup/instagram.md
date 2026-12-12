# Instagram: assisted posting

Instagram needs no setup. You do not create a developer app, link a Facebook Page, or switch
your account to Business or Creator. A personal account works as it is.

Fanout does not post to Instagram on its own. Instagram's publishing API only accepts
Business or Creator accounts, and its only path without a Facebook Page needs the video at a
public web address, which Fanout never uses. Instead, Fanout gets each post ready and you click
Share on instagram.com.

## Add your account

1. Open **Accounts**.
2. On the Instagram card, type your Instagram username (with or without `@`).
3. Click **Add Instagram**.

Fanout saves only the username. Nothing goes to the keychain and Fanout never signs in to
Instagram.

## Post a video

1. In **Compose**, choose the video, write the caption, tick Instagram, and click
   **Publish now**. Fanout checks the caption and video against Instagram's limits (below).
2. In **Dashboard**, the Instagram row shows **Ready for you to post**. Click
   **Post on Instagram**. Fanout:
   - copies the caption to the clipboard (if Windows refuses, the caption appears in a box
     to copy by hand);
   - opens instagram.com in your browser;
   - opens the video's folder in File Explorer with the file selected.
3. On instagram.com, click **Create (+)**, drag the video in, paste the caption, and click
   **Share**.
4. Back in Fanout, click **Mark as posted**. Paste the link to your reel if you want
   **Open post** to go straight to it; leave it empty and it opens your profile. Only links
   on `www.instagram.com` starting with `/reel/` or `/p/` are accepted.

The row then shows **Posted by you**. Fanout never retries or re-posts an Instagram job.

## Limits Fanout checks

| What | Limit |
|---|---|
| Caption | 2,200 characters |
| Hashtags | 30 |
| Mentions | 20 |
| Video length | 3 seconds to 15 minutes |
| File size | 300 MB |

These are Instagram's documented Reels limits. Limits for uploads on instagram.com itself
are not yet confirmed (`docs/verification-2026-12.md` row 9).

## Remove it

Click **Disconnect** on the account row. Fanout deletes the saved username. Nothing on your
Instagram account changes, because Fanout never had access to it.
