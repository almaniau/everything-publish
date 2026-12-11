import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { job } from '../test/fixtures';

const api = { listJobs: vi.fn(), retryJob: vi.fn(), openPost: vi.fn() };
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
});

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
});
