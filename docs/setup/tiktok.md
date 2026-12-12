# Connect TikTok

Fanout sends each video to your **TikTok app as a draft**. TikTok then shows a notification on
your phone: open it, paste the caption, choose who can see the video, and post. Fanout never
posts publicly on its own; TikTok only allows that for apps that pass its audit.

There are two parts. **Part A** is done once, by whoever builds Fanout (about 20 minutes, free).
After that, the person using Fanout only does **Part B**. No Fanout server is involved: the
computer talks to TikTok directly, and the sign-in is kept in Windows Credential Manager.

## Part B: connect and post (the person using Fanout)

1. Open Fanout, go to **Accounts**, and click **Connect TikTok**.
2. Your web browser opens a TikTok page. Sign in to your TikTok account and click
   **Authorize**. Leave every permission ticked.
3. The browser says you can close it. Back in Fanout, your account appears under
   **Connected accounts**. Done.

To post:

1. In **Compose**, tick your TikTok account, write the caption, and click **Publish now**.
2. On the **Dashboard**, the row changes to **Draft in your TikTok app**. Click **Copy caption**.
3. On your phone, open TikTok. Tap the notification (or **Profile > Drafts / Inbox**), paste the
   caption, choose who can see it, and tap **Post**.

TikTok allows only about 5 drafts waiting at a time. If Fanout says the limit is reached, post or
delete the waiting drafts in the TikTok app, then click **Retry**.

## Part A: build TikTok sign-in into Fanout (once)

### A1. Create a TikTok developer app

1. Go to <https://developers.tiktok.com/> and log in (any TikTok account works).
2. **Manage apps > Connect an app**. Name it `Fanout`. Category: anything that fits (for
   example **Video**). Description: `Personal tool that sends my videos to my TikTok drafts.`
3. TikTok checks the app's links by fetching a file from them, and github.com repository pages
   cannot serve one, so the links use the project's free GitHub Pages site. Once, on GitHub:
   **Settings > Pages > Build and deployment**: Source **Deploy from a branch**, branch
   `phase-5-tiktok` (after merging: `main`), folder **/docs**, **Save**. After a minute,
   <https://almaniau.github.io/everything-publish/> shows the Fanout home page.
4. In the TikTok form:
   - **Terms of Service URL:** `https://almaniau.github.io/everything-publish/terms.html`
   - **Privacy Policy URL:** `https://almaniau.github.io/everything-publish/privacy.html`
   - Platforms: tick **Desktop**. **Web/Desktop URL:** `https://almaniau.github.io/everything-publish/`
   - When TikTok asks you to **Verify URL prefix**, download its `tiktok....txt` file, add it to
     the repository's `docs/` folder (already done for this app), and click **Verify**.
5. Click **Save** (top right). Do **not** click Submit for review yet; see A3.

### A2. Add Login Kit and the Content Posting API

1. **Add products > Login Kit**. Under Desktop, add the redirect URI
   `http://127.0.0.1:*/callback` exactly (the `*` lets Fanout pick a free port each time).
2. **Add products > Content Posting API**. Leave **Direct Post** turned **off**. Fanout only uses
   upload to drafts.
3. Scopes should list `user.info.basic` and `video.upload`. Fanout asks for nothing else.

### A3. Let the TikTok account use the app

Pick one:

- **Sandbox (no review, try this first):** open the app's **Sandbox** tab, create a sandbox,
  and add the TikTok account that will post as a **target user** (up to 10 accounts). Use the
  sandbox **Client key** and **Client secret** in A4.
- **Submit for review (only if the sandbox refuses uploads):** if Part B fails with a message
  that the app is not allowed to upload, go back to the **Production** tab, fill in the
  **App review** section as below, and click **Submit for review**. Review takes days to two
  weeks. After approval, use the production **Client key** and **Client secret**.

For the review box "Explain how each product and scope works", paste:

> Fanout is a free desktop app (Windows) that helps one creator publish their own videos.
> Login Kit: the user clicks Connect TikTok, signs in through TikTok's page in their browser,
> and Fanout receives the authorization code on a local 127.0.0.1 address using PKCE. Tokens
> are stored only in the operating system's credential store on the user's computer; there is
> no Fanout server. Scope user.info.basic: shows the connected account's display name so the
> user knows which account is connected. Scope video.upload (Content Posting API, upload to
> inbox): when the user clicks Publish, Fanout uploads the chosen video file to the user's TikTok
> drafts. The user then opens the TikTok app, adds the caption, chooses who can see it, and
> posts. Fanout never posts directly. Disconnect revokes the token.

For the demo video (mp4 or mov, up to 50 MB), screen-record: Accounts > Connect TikTok, the
TikTok sign-in and Authorize page, the connected account in Fanout, Compose with TikTok ticked
and Publish now, the Dashboard showing "Draft in your TikTok app", then the draft opening in the
TikTok app on a phone (a phone recording is fine as a second file).

### A4. Add them to GitHub and rebuild the installer

1. On GitHub, open the Fanout repository, **Settings > Secrets and variables > Actions >
   New repository secret**.
2. Name `FANOUT_TIKTOK_CLIENT_KEY`, value: the Client key. **Add secret**.
3. Again: name `FANOUT_TIKTOK_CLIENT_SECRET`, value: the Client secret. **Add secret**.
4. Open the latest **windows-installer** run on the branch and click **Re-run all jobs** (or
   push any commit). Install the new `fanout-windows-installer` artifact; its **Connect TikTok**
   works with no further setup.

Never paste the secret into a chat, an issue, or a file in the repository. Like Google's, a
desktop app's TikTok secret can be pulled out of the installer by a determined person; keeping
it out of the repository just stops strangers from using your app's draft limits.

### Advanced: use your own TikTok app instead

On a copy of Fanout without built-in sign-in, do A1 to A3, then paste the Client key and secret
in **Settings > Developer credentials** (platform **TikTok**, **Save credentials**) and click
**Connect TikTok**. A client saved in Settings is always used before the built-in one.

## Limits you should know

| Limit | What happens in Fanout |
|---|---|
| About 5 drafts waiting at a time | The job fails with "TikTok allows only a few drafts waiting in your inbox". Post or delete drafts in the TikTok app, then **Retry**. |
| Videos up to 10 minutes and 4 GB | Compose refuses longer or larger files before anything is sent. |
| Captions up to 2,200 characters | Compose counts them. TikTok drafts carry no caption: use **Copy caption** and paste it in the app. |
| Sign-in expires after about a year | The row says **Reconnect needed**: click **Connect TikTok** again. |

## Disconnect

**Accounts > Disconnect** tells TikTok to cancel Fanout's access and deletes the sign-in from
Credential Manager. You can also remove Fanout in the TikTok app under **Settings and privacy >
Security > Manage app permissions**.
