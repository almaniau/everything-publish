# Connect Instagram and Facebook

Fanout posts Instagram Reels and Facebook Page videos with your own free Meta app. No Fanout
server is involved: your computer talks to Meta directly, and your sign-in is kept in Windows
Credential Manager. One Meta sign-in connects every Facebook Page you choose plus the Instagram
account linked to each. Setup takes about 15 minutes, once.

## 1. Get your Instagram account ready

Meta's publishing API only works for an Instagram **Business** or **Creator** account that is
linked to a **Facebook Page** you manage. Personal Instagram accounts and personal Facebook
profiles cannot be posted to.

1. Instagram app, **Settings > Account type and tools > Switch to professional account**. Pick
   Creator or Business.
2. Link it to your Facebook Page: on Facebook, open the Page, **Settings > Linked accounts >
   Instagram**, and connect. (Meta also offers this in Accounts Center.)

If you only want to post to a Facebook Page, skip this step.

## 2. Create a Meta app

1. Go to <https://developers.facebook.com/>, sign in with the Facebook account that manages the
   Page, and accept the developer terms if asked.
2. **My Apps > Create App**. Choose the **Business** app type (if Meta asks for a use case
   first, pick **Other**, then **Business**). Name it `Fanout`. You can leave the business
   portfolio empty.
3. Leave the app in **Development** mode. You do not need App Review: as the app's admin you
   can use every permission Fanout asks for on your own Pages and Instagram account.

## 3. Add Facebook Login for Business

1. In the app dashboard, **Add product > Facebook Login for Business > Set up**.
2. **Facebook Login for Business > Settings**:
   - **Client OAuth login**: on. **Web OAuth login**: on.
   - **Valid OAuth Redirect URIs**: add exactly `http://localhost:53682/callback` and save.

   Meta allows `localhost` redirects for apps in Development mode. The sign-in comes back to
   Fanout on your own computer only (Fanout listens on `127.0.0.1`, which no other device can
   reach). If port 53682 is taken on your PC, choose another port in Fanout's Settings and
   register `http://localhost:<that port>/callback` here instead: the two must match.

## 4. Copy the App ID and App Secret

1. **App settings > Basic**.
2. Copy the **App ID**, then click **Show** next to **App secret** and copy it.

## 5. Add the app to Fanout and connect

1. Fanout, **Settings > Developer credentials**. Platform **Meta (Facebook and Instagram)**,
   paste the App ID and App secret, keep the redirect port at 53682 (or the one you
   registered), click **Save credentials**. The secret goes to Credential Manager, never to
   Fanout's database.
2. **Accounts > Facebook Page > Connect Meta**. Your browser opens Facebook. Continue as
   yourself, then on **Edit access** tick the Pages and the Instagram account you want Fanout
   to post to, and approve.
3. Each Page and each linked Instagram account appears under **Connected accounts**.

Fanout asks for: `pages_show_list`, `pages_read_engagement`, `pages_manage_posts`,
`instagram_basic`, and `instagram_content_publish`. Nothing that reads your messages or
personal profile.

## Posting

- In **Compose**, tick the Instagram account, the Page, or both. The post text becomes the
  Instagram caption and the Facebook description.
- **Instagram**: the caption may be up to 2,200 characters with at most 30 hashtags and 20
  @mentions; Compose counts them. **Share to feed** (on by default) also shows the reel in
  your profile grid; turn it off to keep it in the Reels tab only.
- **Facebook**: a vertical 9:16 clip of 3 to 90 seconds (at least 540 x 960) goes up as a
  **Facebook Reel**. Anything else goes up as a regular **Page video**. Compose tells you which
  before you publish.
- **Open post** on the Dashboard opens the reel or video. For an Instagram post that Fanout
  could only confirm after a crash, it opens your profile instead.

## Limits you should know

| Limit | What happens in Fanout |
|---|---|
| Instagram allows a fixed number of API posts per account per 24 hours (Meta documents 50; some accounts show 100) | Fanout reads your live limit before each Instagram post. When it is used up, the post fails with "Instagram's limit of API posts in 24 hours is used up" before anything is uploaded. Retry once the oldest of those posts is a day old. |
| Facebook allows 30 API Reels per Page per 24 hours | The post fails with Meta's rate-limit message. Click **Retry** on the Dashboard later. |
| Instagram Reels: 3 seconds to 15 minutes, up to 300 MB | Checked before upload. |
| Facebook Page video: up to 4 hours and 10 GB | Checked before upload. |
| Your Facebook sign-in lasts about 60 days | Posting keeps working after that: Page access does not expire unless you change your Facebook password, remove the app, or lose your Page role. The 60-day sign-in is only used to revoke Fanout's access when you disconnect. |
| Meta's yearly **Data Use Checkup** | Meta emails the app's admin once a year. Complete it in the app dashboard (a few checkboxes), or Meta restricts the app and posting stops. |
| Disconnect | Removing the last Meta account in Fanout revokes Fanout's access at Meta (if the 60-day sign-in is still valid), then deletes the tokens from Credential Manager. To be sure, you can also remove the app under Facebook **Settings > Business integrations**. |

## Troubleshooting

- **"Grant Fanout access to at least one Facebook Page you manage"**: you did not tick a Page in
  **Edit access**. Connect again and tick it.
- **No Instagram account appears after connecting**: the Instagram account is not
  Business/Creator, is not linked to that Page, or was not ticked in **Edit access**. Fix it
  (step 1), then **Connect Meta** again.
- **"Meta rejected the app ID or secret"**: check both in Settings (delete and re-add the
  credential).
- **Facebook says "URL blocked" or the redirect URI is not allowed**: the redirect in step 3 must
  be exactly `http://localhost:<port>/callback` with the same port as in Fanout's Settings.
- **"Port 53682 is already in use"**: another program is using it. Pick another port in
  Settings and register the matching redirect in step 3.
- **Facebook reports an invalid scope or permission**: the app is probably not a **Business**
  app with **Facebook Login for Business**. Create one as in step 2.
- **Reconnect needed** on an account: Meta ended Fanout's access (password change, removed
  app, lost Page role, or a missed Data Use Checkup). Click **Connect Meta** again, then
  **Retry** the post on the Dashboard.
