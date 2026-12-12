import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  blueskyAccount,
  instagramAccount,
  job,
  manualJob,
  tiktokAccount,
  ttCredential,
  video,
  youtubeAccount,
  ytCredential,
} from '../test/fixtures';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

const { api, MANUAL, PUBLISHABLE } = await import('./ipc');

beforeEach(() => {
  invoke.mockReset();
});

describe('publishing ipc', () => {
  it('parses accounts and rejects leaked token fields', async () => {
    invoke.mockResolvedValue([blueskyAccount]);
    await expect(api.listAccounts()).resolves.toEqual([blueskyAccount]);
    invoke.mockResolvedValue([{ ...blueskyAccount, access_token: 'leak' }]);
    await expect(api.listAccounts()).rejects.toMatchObject({ code: 'internal' });
  });

  it('connects with a handle and cancels', async () => {
    invoke.mockResolvedValue(blueskyAccount);
    await expect(api.connectBluesky('alice.test')).resolves.toEqual(blueskyAccount);
    expect(invoke).toHaveBeenCalledWith('connect_bluesky', { handle: 'alice.test' });
    invoke.mockResolvedValue(null);
    await expect(api.cancelConnect()).resolves.toBeUndefined();
    expect(invoke).toHaveBeenLastCalledWith('cancel_connect', undefined);
    await expect(api.disconnectAccount(blueskyAccount.id)).resolves.toBeUndefined();
    expect(invoke).toHaveBeenLastCalledWith('disconnect_account', { id: blueskyAccount.id });
  });

  it('connects YouTube with a saved credential', async () => {
    invoke.mockResolvedValue(youtubeAccount);
    await expect(api.connectYoutube(ytCredential.id)).resolves.toEqual(youtubeAccount);
    expect(invoke).toHaveBeenCalledWith('connect_youtube', { credentialId: ytCredential.id });
  });

  it('connects YouTube with the built-in sign-in and reports whether it exists', async () => {
    invoke.mockResolvedValue(youtubeAccount);
    await expect(api.connectYoutube(null)).resolves.toEqual(youtubeAccount);
    expect(invoke).toHaveBeenLastCalledWith('connect_youtube', { credentialId: null });
    invoke.mockResolvedValue({ youtube: true, tiktok: false });
    await expect(api.signInSetup()).resolves.toEqual({ youtube: true, tiktok: false });
    expect(invoke).toHaveBeenLastCalledWith('sign_in_setup', undefined);
    invoke.mockResolvedValue({ youtube: true, tiktok: false, client_id: 'x' });
    await expect(api.signInSetup()).rejects.toThrow();
  });

  it('connects TikTok with the built-in sign-in or a saved client, and can publish there', async () => {
    invoke.mockResolvedValue(tiktokAccount);
    await expect(api.connectTiktok(null)).resolves.toEqual(tiktokAccount);
    expect(invoke).toHaveBeenLastCalledWith('connect_tiktok', { credentialId: null });
    await api.connectTiktok(ttCredential.id);
    expect(invoke).toHaveBeenLastCalledWith('connect_tiktok', { credentialId: ttCredential.id });
    expect(PUBLISHABLE).toContain('tiktok');
    expect(MANUAL).not.toContain('tiktok');
  });

  it('adds Instagram by username and hands over manual posts', async () => {
    invoke.mockResolvedValue(instagramAccount);
    await expect(api.addManualAccount('instagram', 'me.reels')).resolves.toEqual(instagramAccount);
    expect(invoke).toHaveBeenLastCalledWith('add_manual_account', { platform: 'instagram', handle: 'me.reels' });
    invoke.mockResolvedValue({ caption: 'New reel' });
    await expect(api.manualCaption(manualJob.id)).resolves.toEqual({ caption: 'New reel' });
    expect(invoke).toHaveBeenLastCalledWith('manual_caption', { id: manualJob.id });
    invoke.mockResolvedValue({ caption: 'New reel', path: '/v/clip.mp4' });
    await expect(api.manualCaption(manualJob.id)).rejects.toMatchObject({ code: 'internal' });
    invoke.mockResolvedValue(null);
    await expect(api.startManualPost(manualJob.id)).resolves.toBeUndefined();
    expect(invoke).toHaveBeenLastCalledWith('start_manual_post', { id: manualJob.id });
    const posted = { ...manualJob, status: 'limited', error_code: 'manual', remote_url: 'https://www.instagram.com/me.reels/' };
    invoke.mockResolvedValue(posted);
    await expect(api.markPosted(manualJob.id, null)).resolves.toEqual(posted);
    expect(invoke).toHaveBeenLastCalledWith('mark_posted', { id: manualJob.id, url: null });
  });

  it('chooses and lists videos', async () => {
    invoke.mockResolvedValue(null);
    await expect(api.chooseVideo()).resolves.toBeNull();
    invoke.mockResolvedValue(video);
    await expect(api.chooseVideo()).resolves.toEqual(video);
    invoke.mockResolvedValue([video]);
    await expect(api.listVideos()).resolves.toEqual([video]);
  });

  it('publishes, lists, retries, and opens jobs', async () => {
    const input = {
      video_id: video.id,
      account_ids: [blueskyAccount.id],
      text: 'hi',
      alt: null,
      title: 'My short',
      privacy: 'unlisted' as const,
      made_for_kids: false,
    };
    invoke.mockResolvedValue([job]);
    await expect(api.publishNow(input)).resolves.toEqual([job]);
    expect(invoke).toHaveBeenCalledWith('publish_now', { input });
    await expect(api.listJobs()).resolves.toEqual([job]);
    invoke.mockResolvedValue({ ...job, status: 'pending' });
    await api.retryJob(job.id);
    expect(invoke).toHaveBeenLastCalledWith('retry_job', { id: job.id });
    invoke.mockResolvedValue(null);
    await expect(api.openPost(job.id)).resolves.toBeUndefined();
    expect(invoke).toHaveBeenLastCalledWith('open_post', { id: job.id });
  });

  it('passes network, remote, and canceled error codes through', async () => {
    for (const code of ['network', 'remote', 'canceled'] as const) {
      invoke.mockRejectedValue({ code, message: 'm' });
      await expect(api.connectBluesky('a.test')).rejects.toMatchObject({ code, message: 'm' });
    }
  });
});
