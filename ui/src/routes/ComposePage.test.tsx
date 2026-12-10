import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { blueskyAccount, job, video } from '../test/fixtures';

const api = {
  listAccounts: vi.fn(),
  listVideos: vi.fn(),
  chooseVideo: vi.fn(),
  publishNow: vi.fn(),
};
vi.mock('../lib/ipc', async (orig) => ({ ...(await orig<typeof import('../lib/ipc')>()), api }));

const { ComposePage } = await import('./ComposePage');
const { IpcError } = await import('../lib/ipc');

const other = { ...video, id: '01930000-0000-7000-8000-0000000000b2', file_name: 'other.mov', title: 'other' };

beforeEach(() => {
  Object.values(api).forEach((f) => f.mockReset());
  api.listAccounts.mockResolvedValue([blueskyAccount]);
  api.listVideos.mockResolvedValue([video]);
});

describe('ComposePage', () => {
  it('asks for an account first when none is connected', async () => {
    api.listAccounts.mockResolvedValue([]);
    render(<ComposePage onPublished={vi.fn()} />);
    expect(await screen.findByText(/connect a bluesky account/i)).toBeInTheDocument();
  });

  it('picks a video with the native dialog', async () => {
    api.listVideos.mockResolvedValue([]);
    api.chooseVideo.mockResolvedValueOnce(null).mockResolvedValueOnce(other);
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    const choose = await screen.findByRole('button', { name: /choose video/i });
    await user.click(choose);
    expect(screen.getByLabelText(/^video$/i)).toHaveValue('');
    await user.click(choose);
    expect(await screen.findByLabelText(/^video$/i)).toHaveValue(other.id);
    expect(screen.getByText(/1080 × 1920, 12.5 s/)).toBeInTheDocument();
  });

  it('counts graphemes and blocks posts over 300', async () => {
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    const text = await screen.findByLabelText(/post text/i);
    await user.type(text, 'hi 👍🏽');
    expect(screen.getByText('4 / 300')).toBeInTheDocument();
    await user.clear(text);
    await user.click(text);
    await user.paste('x'.repeat(301));
    expect(screen.getByText('301 / 300')).toHaveClass('over');
    expect(screen.getByRole('button', { name: /publish now/i })).toBeDisabled();
  });

  it('requires a video and an account', async () => {
    api.listVideos.mockResolvedValue([]);
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    await user.click(await screen.findByRole('checkbox', { name: /@alice.test/ }));
    expect(screen.getByRole('button', { name: /publish now/i })).toBeDisabled();
  });

  it('publishes to the chosen accounts', async () => {
    api.publishNow.mockResolvedValue([job]);
    const onPublished = vi.fn();
    const user = userEvent.setup();
    render(<ComposePage onPublished={onPublished} />);
    await user.selectOptions(await screen.findByLabelText(/^video$/i), video.id);
    await user.type(screen.getByLabelText(/post text/i), 'Hello #fanout');
    await user.click(screen.getByRole('checkbox', { name: /@alice.test/ }));
    await user.click(screen.getByRole('button', { name: /publish now/i }));
    expect(api.publishNow).toHaveBeenCalledWith({
      video_id: video.id,
      account_ids: [blueskyAccount.id],
      text: 'Hello #fanout',
      alt: null,
    });
    await waitFor(() => expect(onPublished).toHaveBeenCalled());
  });

  it('sends alt text and toggles accounts off again', async () => {
    api.publishNow.mockResolvedValue([job]);
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    await user.selectOptions(await screen.findByLabelText(/^video$/i), video.id);
    const box = screen.getByRole('checkbox', { name: /@alice.test/ });
    await user.click(box);
    await user.click(box);
    expect(screen.getByRole('button', { name: /publish now/i })).toBeDisabled();
    await user.click(box);
    await user.type(screen.getByLabelText(/alt text/i), 'A cat');
    await user.click(screen.getByRole('button', { name: /publish now/i }));
    expect(api.publishNow).toHaveBeenCalledWith(expect.objectContaining({ alt: 'A cat' }));
  });

  it('shows publish and load errors', async () => {
    api.publishNow.mockRejectedValue(new IpcError('invalid', 'Video too long.'));
    const user = userEvent.setup();
    const { unmount } = render(<ComposePage onPublished={vi.fn()} />);
    await user.selectOptions(await screen.findByLabelText(/^video$/i), video.id);
    await user.click(screen.getByRole('checkbox', { name: /@alice.test/ }));
    await user.click(screen.getByRole('button', { name: /publish now/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Video too long.');
    unmount();
    api.listVideos.mockRejectedValue(new IpcError('internal', 'db down'));
    render(<ComposePage onPublished={vi.fn()} />);
    expect(await screen.findByRole('alert')).toHaveTextContent('db down');
  });

  it('reports a failed probe', async () => {
    api.chooseVideo.mockRejectedValue(new IpcError('not_found', 'ffprobe was not found.'));
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    await user.click(await screen.findByRole('button', { name: /choose video/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent('ffprobe was not found.');
  });
});
