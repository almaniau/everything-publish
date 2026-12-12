# Connect YouTube

There are two parts. **Part A** is done once, by whoever builds Fanout (about 15 minutes, free).
After that, the person using Fanout only does **Part B**: click one button and sign in with
Google. No Fanout server is involved: the computer talks to Google directly, and the sign-in is
kept in Windows Credential Manager.

## Part B: connect (the person using Fanout)

1. Open Fanout, go to **Accounts**, and click **Connect YouTube**.
2. Your web browser opens a Google page. Choose the Google account that has your YouTube channel.
3. Google may say **"Google hasn't verified this app"**. This is expected: click **Advanced**,
   then **Go to Fanout (unsafe)**. The warning only means Google has not reviewed this
   private copy of Fanout.
4. If Google shows boxes for what Fanout may do, tick them all, then click **Continue**.
5. The browser says you can close it. Back in Fanout, your channel appears under
   **Connected accounts**. Done.

## Part A: build Google sign-in into Fanout (once)

### A1. Create a Google Cloud project

1. Go to <https://console.cloud.google.com/> and sign in with any Google account you control.
2. Top bar, project picker, **New project**. Name it `Fanout`. Click **Create**, then select it.

### A2. Turn on the YouTube Data API

1. **APIs & Services > Library**.
2. Search for **YouTube Data API v3**, open it, click **Enable**.

### A3. Set up the consent screen

1. **APIs & Services > OAuth consent screen** (also shown as **Google Auth Platform**).
2. User type **External**. App name `Fanout`, your email as the support and developer contact.
3. Scopes: you can skip this page. Fanout asks for `youtube.upload` and `youtube.readonly` when
   it connects.
4. **Audience / Publishing status: click Publish app** so the status reads **In production**.
   While it says **Testing**, Google signs the user out every 7 days.
   You do not need Google's app verification for a single user; it only removes the
   "hasn't verified this app" screen in Part B.

### A4. Create the OAuth client

1. **APIs & Services > Credentials > Create credentials > OAuth client ID**.
2. Application type: **Desktop app**. Name: `Fanout desktop`. Click **Create**.
3. Keep the dialog open: you need the **Client ID** and **Client secret** next.

### A5. Add them to GitHub and rebuild the installer

1. On GitHub, open the Fanout repository, **Settings > Secrets and variables > Actions >
   New repository secret**.
2. Name `FANOUT_GOOGLE_CLIENT_ID`, value: the Client ID. **Add secret**.
3. Again: name `FANOUT_GOOGLE_CLIENT_SECRET`, value: the Client secret. **Add secret**.
4. **Actions > windows-installer > Run workflow** (or push any commit). Install the new
   `fanout-windows-installer` artifact; its **Connect YouTube** works with no further setup.

Never paste the secret into a chat, an issue, or a file in the repository. Google treats a
desktop app's client secret as not truly secret (anyone with the app could extract it), so
building it in is normal; keeping it out of the repository just stops others from using your
project's daily upload limit.

### Advanced: use your own Google client instead

On a copy of Fanout without built-in sign-in, do A1 to A4, then paste the Client ID and secret
in **Settings > Developer credentials** (platform **YouTube**, **Save credentials**) and click
**Connect YouTube**. A client saved in Settings is always used before the built-in one.

## Posting

- In **Compose**, tick your channel. Fill in **Title**, **Who can see it**, and the
  **made for kids** question (YouTube requires an answer; Fanout never guesses it).
- A vertical or square video of 3 minutes or less becomes a **Short**. Compose tells you which
  one you will get before you publish. YouTube decides this; there is no setting for it.
- Try **Unlisted** first.

## Limits you should know

| Limit | What happens in Fanout |
|---|---|
| About 100 uploads per day per Google project | Further uploads fail with "YouTube's daily upload limit for your Google Cloud project is used up. It resets at midnight Pacific time". Retry the next day. |
| Uploads may be locked to **private** until your project passes Google's free YouTube API audit | The post shows **Published with limits** and explains it, never "Published". Google's own docs disagree on whether this still applies, so your first public upload settles it. To lift it, submit the YouTube API Services audit form (<https://support.google.com/youtube/contact/yt_api_form>). A video that was locked may need re-uploading after the audit. |
| Disconnect | Fanout revokes the sign-in at Google, then deletes it from Credential Manager. |

## Troubleshooting

- **"This Google account has no YouTube channel"**: create a channel at youtube.com first, then
  connect again.
- **"Check them in Settings"** while connecting: the Client ID or secret is wrong (in the GitHub
  secrets or in Settings), or the client type is not **Desktop app**.
- **"YouTube sign-in is not built into this copy of Fanout"**: the installer was built before
  the GitHub secrets were added (Part A5). Rebuild and reinstall.
- **Reconnect needed** on the account: Google ended the sign-in (password change, revoked
  access, or the consent screen is still in **Testing**). Click **Connect YouTube** again, then
  **Retry** the post on the Dashboard.
