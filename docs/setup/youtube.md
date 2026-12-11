# Connect YouTube

Fanout uploads to YouTube with your own free Google Cloud project. No Fanout server is involved:
your computer talks to Google directly, and your sign-in is kept in Windows Credential Manager.
Setup takes about 10 minutes, once.

## 1. Create a Google Cloud project

1. Go to <https://console.cloud.google.com/> and sign in with the Google account that owns your
   YouTube channel.
2. Top bar, project picker, **New project**. Name it `Fanout`. Click **Create**, then select it.

## 2. Turn on the YouTube Data API

1. **APIs & Services > Library**.
2. Search for **YouTube Data API v3**, open it, click **Enable**.

## 3. Set up the consent screen

1. **APIs & Services > OAuth consent screen** (also shown as **Google Auth Platform**).
2. User type **External**. App name `Fanout`, your email as the support and developer contact.
3. Scopes: you can skip this page. Fanout asks for `youtube.upload` and `youtube.readonly` when
   you connect.
4. **Audience / Publishing status: click Publish app** so the status reads **In production**.
   While it says **Testing**, Google signs you out every 7 days.
   You do not need Google's app verification for your own use. When you connect, Google shows a
   "Google hasn't verified this app" screen: click **Advanced**, then **Go to Fanout (unsafe)**.
   That warning is about your own project, which only you use.

## 4. Create the OAuth client

1. **APIs & Services > Credentials > Create credentials > OAuth client ID**.
2. Application type: **Desktop app**. Name: `Fanout desktop`. Click **Create**.
3. Copy the **Client ID** and **Client secret**.

Desktop clients accept a sign-in that returns to `127.0.0.1` on any port, which is what Fanout
uses. You do not add a redirect URI.

## 5. Add the client to Fanout and connect

1. Fanout, **Settings > Developer credentials**. Platform **YouTube**, paste the Client ID and
   Client secret, click **Save credentials**. The secret goes to Credential Manager, never to
   Fanout's database.
2. **Accounts > YouTube > Connect YouTube**. Your browser opens Google's sign-in. Choose the
   account and channel, approve, and return to Fanout.
3. Your channel appears under **Connected accounts**.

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
- **"Check them in Settings"** while connecting: the Client ID or secret is wrong, or the client
  type is not **Desktop app**.
- **Reconnect needed** on the account: Google ended the sign-in (password change, revoked
  access, or the consent screen is still in **Testing**). Click **Connect YouTube** again, then
  **Retry** the post on the Dashboard.
