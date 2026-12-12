# Install Fanout on Windows

Fanout runs on Windows 10 (version 1803 or later) and Windows 11, 64-bit. The installer is free, unsigned for now, and installs for your user account only, so it doesn't need administrator rights.

## 1. Download

1. Sign in to GitHub. Downloading build artifacts requires a GitHub login.
2. Open the repository's **Actions** tab and choose the **windows-installer** workflow.
3. Open the latest successful run (green check) for the branch you want, for example `phase-2w-windows` or `main`.
4. Under **Artifacts**, download `fanout-windows-installer`. It is a zip holding `Fanout_<version>_x64-setup.exe`.
5. Extract the zip.

Artifacts are kept for 14 days. To build a fresh one, open the workflow and click **Run workflow**.

## 2. Install

1. Double-click `Fanout_<version>_x64-setup.exe`.
2. Windows SmartScreen shows "Windows protected your PC", because the installer isn't code-signed yet. Click **More info**, then **Run anyway**.
3. Follow the installer. Fanout installs into your user profile (`%LOCALAPPDATA%\Fanout`) and adds a Start menu entry.
4. Fanout needs the Microsoft Edge WebView2 runtime. Windows 11 and current Windows 10 already have it. If yours doesn't, the installer downloads it from Microsoft.

FFmpeg is included, so you don't need to install it. Fanout finds the bundled `ffmpeg.exe` and `ffprobe.exe` next to its own program file. To use your own copy, set **Settings > ffmpeg source** to Custom and choose your `ffmpeg.exe`.

## 3. First run

1. Open **Settings**. If a red "Your OS keychain is unavailable" banner appears, Fanout cannot save sign-ins; on a normal Windows account Credential Manager is available and no banner shows.
2. In **Accounts**, connect at least one account:
   - **Bluesky**: enter your handle and click **Connect**.
   - **YouTube**: click **Connect YouTube** and sign in with Google. If Google says it hasn't verified the app, click **Advanced**, then **Go to Fanout**. (This needs the one-time Google setup in [setup/youtube.md](setup/youtube.md) Part A, done by whoever builds Fanout.)
   - **TikTok**: click **Connect TikTok** and sign in to TikTok. Videos arrive in your TikTok app as drafts; you finish posting on your phone. (This needs the one-time TikTok setup in [setup/tiktok.md](setup/tiktok.md) Part A, done by whoever builds Fanout.)
   - **Instagram**: type your username and click **Add Instagram**. No setup and no changes to your Instagram account; see [setup/instagram.md](setup/instagram.md).

   For Bluesky, YouTube, and TikTok, your browser opens the platform's sign-in page. After you approve, the browser hands the sign-in back to Fanout on a one-time address on your own computer (`127.0.0.1`), which no other device can reach.
3. In **Compose**, click **Choose video…**, write the post, tick the accounts, and fill in what each platform asks for (YouTube: title, who can see it, and made for kids). Click **Publish now**.
4. Watch progress in **Dashboard**. Instagram posts wait for you: click **Post on Instagram**, share it on instagram.com, then click **Mark as posted** ([setup/instagram.md](setup/instagram.md)). TikTok rows say **Draft in your TikTok app**: click **Copy caption**, then open TikTok on your phone, paste the caption, and post ([setup/tiktok.md](setup/tiktok.md)). **Open post** opens the post on bsky.app, youtube.com, or instagram.com. "Published with limits" means the platform accepted the post with a restriction, which the row explains.

LinkedIn, Mastodon, and more show as **Coming soon** on the Accounts page; see the roadmap in `docs/PLAN.md` section 9.

## Where Fanout keeps things

| What | Where |
|---|---|
| Program, bundled FFmpeg, licenses | `%LOCALAPPDATA%\Fanout` |
| Database (accounts, videos, jobs; no secrets) | `%APPDATA%\app.fanout.desktop\fanout.db` |
| Logs (redacted, rotated daily) | `%APPDATA%\app.fanout.desktop\logs\` |
| Tokens and client secrets | Windows Credential Manager, **Windows Credentials** tab, entries for `app.fanout.desktop` |

Only your Windows account can open `%APPDATA%`, and Fanout never writes secrets there. If Credential Manager is unavailable, Fanout refuses to store secrets and does not fall back to a file.

## Uninstall and remove all data

1. In **Accounts**, disconnect each account first. This revokes the token where the platform supports it and deletes it from Credential Manager.
2. Uninstall from **Settings > Apps > Installed apps > Fanout**.
3. To also delete your data, remove `%APPDATA%\app.fanout.desktop`.
4. Check Credential Manager for any leftover `app.fanout.desktop` entries and remove them.

## Licenses

Fanout is GPL-3.0-or-later. The installer includes FFmpeg 9.1, a static GPL v3 build from gyan.dev. Its license, build configuration, and source offer are in `%LOCALAPPDATA%\Fanout\licenses\`.

## Troubleshooting

- **"ffprobe was not found":** set **Settings > ffmpeg source** back to Auto or Bundled. If you deleted files from the install folder, reinstall.
- **Sign-in never returns to Fanout:** a firewall or security suite may be blocking `127.0.0.1`. Allow Fanout, or click **Cancel** and try again.
- **"Could not reach …":** check your internet connection. Fanout retries the publish from where it stopped when you click **Retry** in **Dashboard**.
