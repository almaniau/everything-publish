import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  blueskyAccount,
  instagramAccount,
  job,
  metaCredential,
  pageAccount,
  video,
  youtubeAccount,
  ytCredential,
} from '../test/fixtures';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

const { api } = await import('./ipc');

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

  it('connects Meta and returns every Page and Instagram account it saved', async () => {
    invoke.mockResolvedValue([pageAccount, instagramAccount]);
    await expect(api.connectMeta(metaCredential.id)).resolves.toEqual([pageAccount, instagramAccount]);
    expect(invoke).toHaveBeenCalledWith('connect_meta', { credentialId: metaCredential.id });
    invoke.mockResolvedValue([{ ...pageAccount, page_token: 'leak' }]);
    await expect(api.connectMeta(metaCredential.id)).rejects.toMatchObject({ code: 'internal' });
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
      share_to_feed: null,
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
