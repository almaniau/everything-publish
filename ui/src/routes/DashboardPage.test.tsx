import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { job, manualJob, tiktokDraftJob } from '../test/fixtures';

const api = {
  listJobs: vi.fn(),
  retryJob: vi.fn(),
  openPost: vi.fn(),
  manualCaption: vi.fn(),
  startManualPost: vi.fn(),
  markPosted: vi.fn(),
};
vi.mock('../lib/ipc', async (orig) => ({ ...(await orig<typeof import('../lib/ipc')>()), api }));

const { DashboardPage } = await import('./DashboardPage');
const { IpcError } = await import('../lib/ipc');

const failed = {
  ...job,
  id: '01930000-0000-7000-8000-0000000000c2',
  status: 'failed' as const,
  phase: null,
  progress_pct: null,
  error_code: 'transient',
  error_message: 'Bluesky is unavailable.',
};
const published = {
  ...job,
  id: '01930000-0000-7000-8000-0000000000c3',
  status: 'published' as const,
  phase: null,
  progress_pct: 100,
  remote_url: 'https://bsky.app/profile/did:plc:alice123/post/3k',
};

beforeEach(() => {
  Object.values(api).forEach((f) => f.mockReset());
  api.listJobs.mockResolvedValue([job, failed, published]);
  api.retryJob.mockResolvedValue({ ...failed, status: 'pending' });
  api.openPost.mockResolvedValue(undefined);
  api.manualCaption.mockResolvedValue({ caption: 'New reel #fanout' });
  api.startManualPost.mockResolvedValue(undefined);
  api.markPosted.mockResolvedValue({ ...manualJob, status: 'limited', error_code: 'manual' });
});

function clipboard(writeText: (text: string) => Promise<void>) {
  const spy = vi.fn(writeText);
  Object.defineProperty(navigator, 'clipboard', { value: { writeText: spy }, configurable: true });
  return spy;
}

describe('DashboardPage', () => {
  it('shows each job with its status and progress', async () => {
    render(<DashboardPage pollMs={60_000} />);
    const rows = await screen.findAllByRole('row');
    expect(rows).toHaveLength(4);
    expect(rows[1]).toHaveTextContent(/uploading/i);
    expect(within(rows[1] as HTMLElement).getByRole('progressbar')).toHaveAttribute('value', '40');
    expect(rows[2]).toHaveTextContent('Bluesky is unavailable.');
    expect(rows[3]).toHaveTextContent(/published/i);
  });

  it('shows an empty state', async () => {
    api.listJobs.mockResolvedValue([]);
    render(<DashboardPage pollMs={60_000} />);
    expect(await screen.findByText(/no posts yet/i)).toBeInTheDocument();
  });

  it('retries failed jobs and opens published posts', async () => {
    const user = userEvent.setup();
    render(<DashboardPage pollMs={60_000} />);
    await user.click(await screen.findByRole('button', { name: /retry/i }));
    expect(api.retryJob).toHaveBeenCalledWith(failed.id);
    await waitFor(() => expect(api.listJobs).toHaveBeenCalledTimes(2));
    await user.click(screen.getByRole('button', { name: /open post/i }));
    expect(api.openPost).toHaveBeenCalledWith(published.id);
  });

  it('polls for updates', async () => {
    render(<DashboardPage pollMs={10} />);
    await waitFor(() => expect(api.listJobs.mock.calls.length).toBeGreaterThanOrEqual(3));
  });

  it('shows errors from loading and actions', async () => {
    api.listJobs.mockRejectedValueOnce(new IpcError('internal', 'db down'));
    const user = userEvent.setup();
    const { unmount } = render(<DashboardPage pollMs={60_000} />);
    expect(await screen.findByRole('alert')).toHaveTextContent('db down');
    unmount();
    render(<DashboardPage pollMs={60_000} />);
    api.openPost.mockRejectedValue(new IpcError('invalid', 'Not a Bluesky address.'));
    await user.click(await screen.findByRole('button', { name: /open post/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Not a Bluesky address.');
  });

  it('explains posts published with limits and still links to them', async () => {
    api.listJobs.mockResolvedValue([
      {
        ...published,
        platform: 'youtube',
        account_handle: '@mine',
        status: 'limited',
        error_code: 'private_only',
        error_message: 'YouTube kept this video private.',
        remote_url: 'https://www.youtube.com/shorts/vidA',
      },
    ]);
    render(<DashboardPage pollMs={60_000} />);
    const rows = await screen.findAllByRole('row');
    expect(rows[1]).toHaveTextContent(/published with limits/i);
    expect(rows[1]).toHaveTextContent('YouTube kept this video private.');
    expect(rows[1]).toHaveTextContent('@mine');
    expect(rows[1]).not.toHaveTextContent('@@mine');
    expect(within(rows[1] as HTMLElement).getByText('YouTube kept this video private.')).toHaveClass('hint');
    expect(within(rows[1] as HTMLElement).getByRole('button', { name: /open post/i })).toBeInTheDocument();
  });

  it('names the processing step without assuming Bluesky', async () => {
    api.listJobs.mockResolvedValue([{ ...job, platform: 'youtube', phase: 'remote_processing' }]);
    render(<DashboardPage pollMs={60_000} />);
    const rows = await screen.findAllByRole('row');
    expect(rows[1]).toHaveTextContent(/processing/i);
    expect(rows[1]).not.toHaveTextContent(/bluesky/i);
  });

  it('tells you to finish a TikTok draft on your phone and copies its caption', async () => {
    api.listJobs.mockResolvedValue([tiktokDraftJob]);
    api.manualCaption.mockResolvedValue({ caption: 'Dance #fanout' });
    const user = userEvent.setup();
    const write = clipboard(() => Promise.resolve());
    render(<DashboardPage pollMs={60_000} />);
    const row = (await screen.findByText('@Ann Creates')).closest('tr') as HTMLElement;
    expect(row).toHaveTextContent(/draft in your tiktok app/i);
    expect(row).toHaveTextContent(/open tiktok on your phone/i);
    expect(row).not.toHaveTextContent(/published with limits/i);
    expect(within(row).queryByRole('button', { name: /open post/i })).not.toBeInTheDocument();
    await user.click(within(row).getByRole('button', { name: /copy caption/i }));
    expect(api.manualCaption).toHaveBeenCalledWith(tiktokDraftJob.id);
    expect(write).toHaveBeenCalledWith('Dance #fanout');
    expect(await within(row).findByText(/caption copied/i)).toBeInTheDocument();
    expect(api.startManualPost).not.toHaveBeenCalled();
  });

  it('shows a TikTok caption to copy by hand when the clipboard is refused', async () => {
    api.listJobs.mockResolvedValue([tiktokDraftJob]);
    const user = userEvent.setup();
    clipboard(() => Promise.reject(new Error('not allowed')));
    render(<DashboardPage pollMs={60_000} />);
    await user.click(await screen.findByRole('button', { name: /copy caption/i }));
    expect(await screen.findByLabelText(/caption to copy/i)).toHaveValue('New reel #fanout');
  });

  it('hands a waiting Instagram post over: caption copied, then Instagram opened', async () => {
    api.listJobs.mockResolvedValue([manualJob]);
    const user = userEvent.setup();
    const write = clipboard(() => Promise.resolve());
    render(<DashboardPage pollMs={60_000} />);
    const row = (await screen.findByText('@me.reels')).closest('tr') as HTMLElement;
    expect(row).toHaveTextContent(/ready for you to post/i);
    expect(row).not.toHaveTextContent(/waiting/i);
    await user.click(within(row).getByRole('button', { name: /post on instagram/i }));
    expect(api.manualCaption).toHaveBeenCalledWith(manualJob.id);
    expect(write).toHaveBeenCalledWith('New reel #fanout');
    await waitFor(() => expect(api.startManualPost).toHaveBeenCalledWith(manualJob.id));
    expect(write.mock.invocationCallOrder[0]).toBeLessThan(api.startManualPost.mock.invocationCallOrder[0] ?? 0);
    expect(await screen.findByText(/caption copied/i)).toBeInTheDocument();
    expect(screen.getByText(/click create/i)).toBeInTheDocument();
  });

  it('shows the caption to copy by hand when the clipboard is refused', async () => {
    api.listJobs.mockResolvedValue([manualJob]);
    const user = userEvent.setup();
    clipboard(() => Promise.reject(new Error('not allowed')));
    render(<DashboardPage pollMs={60_000} />);
    await user.click(await screen.findByRole('button', { name: /post on instagram/i }));
    const box = await screen.findByLabelText(/caption to copy/i);
    expect(box).toHaveValue('New reel #fanout');
    expect(box).toHaveAttribute('readonly');
    expect(api.startManualPost).toHaveBeenCalledWith(manualJob.id);
  });

  it('marks a manual post as posted with the reel link or without one', async () => {
    api.listJobs.mockResolvedValue([manualJob]);
    const user = userEvent.setup();
    render(<DashboardPage pollMs={60_000} />);
    await user.click(await screen.findByRole('button', { name: /mark as posted/i }));
    await user.type(screen.getByLabelText(/link to your post/i), ' https://www.instagram.com/reel/A1/ ');
    await user.click(screen.getByRole('button', { name: /confirm/i }));
    expect(api.markPosted).toHaveBeenCalledWith(manualJob.id, 'https://www.instagram.com/reel/A1/');
    await user.click(await screen.findByRole('button', { name: /mark as posted/i }));
    await user.click(screen.getByRole('button', { name: /confirm/i }));
    expect(api.markPosted).toHaveBeenLastCalledWith(manualJob.id, null);
  });

  it('reports a rejected link and keeps the form open', async () => {
    api.listJobs.mockResolvedValue([manualJob]);
    api.markPosted.mockRejectedValue(new IpcError('invalid', 'Paste the link of the Instagram post or reel.'));
    const user = userEvent.setup();
    render(<DashboardPage pollMs={60_000} />);
    await user.click(await screen.findByRole('button', { name: /mark as posted/i }));
    await user.type(screen.getByLabelText(/link to your post/i), 'https://evil.example/');
    await user.click(screen.getByRole('button', { name: /confirm/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent(/paste the link/i);
    expect(screen.getByLabelText(/link to your post/i)).toBeInTheDocument();
  });

  it('shows posts you made as Posted by you with a link', async () => {
    api.listJobs.mockResolvedValue([
      {
        ...manualJob,
        status: 'limited',
        error_code: 'manual',
        error_message: 'You posted this yourself.',
        remote_url: 'https://www.instagram.com/reel/A1/',
      },
    ]);
    render(<DashboardPage pollMs={60_000} />);
    const row = (await screen.findByText('@me.reels')).closest('tr') as HTMLElement;
    expect(row).toHaveTextContent(/posted by you/i);
    expect(row).not.toHaveTextContent(/published with limits/i);
    expect(within(row).getByRole('button', { name: /open post/i })).toBeInTheDocument();
    expect(within(row).queryByRole('button', { name: /mark as posted/i })).not.toBeInTheDocument();
  });
});
