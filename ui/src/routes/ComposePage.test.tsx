import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  blueskyAccount,
  instagramAccount,
  tiktokAccount,
  job,
  landscape,
  video,
  youtubeAccount,
} from '../test/fixtures';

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
    expect(await screen.findByText(/connect an account on the accounts page/i)).toBeInTheDocument();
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
      title: null,
      privacy: null,
      made_for_kids: null,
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

  it('asks for YouTube details only when a YouTube account is selected', async () => {
    api.listAccounts.mockResolvedValue([blueskyAccount, youtubeAccount]);
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    await screen.findByRole('checkbox', { name: /@mine/ });
    expect(screen.queryByLabelText(/^title$/i)).not.toBeInTheDocument();
    await user.click(screen.getByRole('checkbox', { name: /@mine/ }));
    expect(screen.getByLabelText(/^title$/i)).toBeInTheDocument();
    expect(screen.getByRole('checkbox', { name: /@mine/ }).closest('label')).not.toHaveTextContent('@@');
  });

  it('collects YouTube details and publishes them', async () => {
    api.listAccounts.mockResolvedValue([youtubeAccount]);
    api.publishNow.mockResolvedValue([job]);
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    await user.selectOptions(await screen.findByLabelText(/^video$/i), video.id);
    await user.click(screen.getByRole('checkbox', { name: /@mine/ }));
    const publish = screen.getByRole('button', { name: /publish now/i });
    expect(publish).toBeDisabled();
    await user.type(screen.getByLabelText(/^title$/i), 'My short');
    await user.selectOptions(screen.getByLabelText(/who can see it/i), 'unlisted');
    expect(publish).toBeDisabled();
    const kids = screen.getByRole('radio', { name: /no, it's not made for kids/i });
    expect(kids).not.toBeChecked();
    await user.click(kids);
    expect(publish).toBeEnabled();
    await user.type(screen.getByLabelText(/description/i), 'About it');
    await user.click(publish);
    expect(api.publishNow).toHaveBeenCalledWith({
      video_id: video.id,
      account_ids: [youtubeAccount.id],
      text: 'About it',
      alt: null,
      title: 'My short',
      privacy: 'unlisted',
      made_for_kids: false,
    });
  });

  it('explains whether the video will be a YouTube Short', async () => {
    api.listAccounts.mockResolvedValue([youtubeAccount]);
    api.listVideos.mockResolvedValue([video, landscape]);
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    await user.selectOptions(await screen.findByLabelText(/^video$/i), video.id);
    await user.click(screen.getByRole('checkbox', { name: /@mine/ }));
    expect(screen.getByText(/will be a youtube short/i)).toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText(/^video$/i), landscape.id);
    expect(screen.getByText(/regular video/i)).toBeInTheDocument();
  });

  it('blocks YouTube titles over 100 characters', async () => {
    api.listAccounts.mockResolvedValue([youtubeAccount]);
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    await user.selectOptions(await screen.findByLabelText(/^video$/i), video.id);
    await user.click(screen.getByRole('checkbox', { name: /@mine/ }));
    await user.click(screen.getByLabelText(/^title$/i));
    await user.paste('t'.repeat(101));
    await user.selectOptions(screen.getByLabelText(/who can see it/i), 'public');
    await user.click(screen.getByRole('radio', { name: /yes, it's made for kids/i }));
    expect(screen.getByText('101 / 100')).toHaveClass('over');
    expect(screen.getByRole('button', { name: /publish now/i })).toBeDisabled();
  });

  it('allows long descriptions when only YouTube is selected', async () => {
    api.listAccounts.mockResolvedValue([youtubeAccount]);
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    await user.selectOptions(await screen.findByLabelText(/^video$/i), video.id);
    await user.click(screen.getByRole('checkbox', { name: /@mine/ }));
    await user.type(screen.getByLabelText(/^title$/i), 'T');
    await user.selectOptions(screen.getByLabelText(/who can see it/i), 'private');
    await user.click(screen.getByRole('radio', { name: /no, it's not made for kids/i }));
    await user.click(screen.getByLabelText(/description/i));
    await user.paste('x'.repeat(301));
    expect(screen.getByRole('button', { name: /publish now/i })).toBeEnabled();
  });

  it('tells you that you post to Instagram yourself', async () => {
    api.listAccounts.mockResolvedValue([instagramAccount]);
    api.publishNow.mockResolvedValue([job]);
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    await user.selectOptions(await screen.findByLabelText(/^video$/i), video.id);
    expect(screen.queryByText(/you post this one yourself/i)).not.toBeInTheDocument();
    await user.click(screen.getByRole('checkbox', { name: /@me.reels/ }));
    expect(screen.getByText(/you post this one yourself/i)).toBeInTheDocument();
    expect(screen.queryByRole('checkbox', { name: /share to feed/i })).not.toBeInTheDocument();
    await user.type(screen.getByLabelText(/caption/i), 'New reel #fanout');
    await user.click(screen.getByRole('button', { name: /publish now/i }));
    expect(api.publishNow).toHaveBeenCalledWith({
      video_id: video.id,
      account_ids: [instagramAccount.id],
      text: 'New reel #fanout',
      alt: null,
      title: null,
      privacy: null,
      made_for_kids: null,
    });
  });

  it('tells you a TikTok video arrives as a draft and checks the caption length', async () => {
    api.listAccounts.mockResolvedValue([tiktokAccount]);
    api.publishNow.mockResolvedValue([job]);
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    await user.selectOptions(await screen.findByLabelText(/^video$/i), video.id);
    expect(screen.queryByText(/draft/i)).not.toBeInTheDocument();
    await user.click(screen.getByRole('checkbox', { name: /@Ann Creates/ }));
    expect(screen.getByText(/as a draft/i)).toHaveTextContent(/phone/i);
    const caption = screen.getByLabelText(/caption/i);
    const publish = screen.getByRole('button', { name: /publish now/i });
    await user.click(caption);
    await user.paste('x'.repeat(2201));
    expect(screen.getByText('2201 / 2200')).toHaveClass('over');
    expect(publish).toBeDisabled();
    await user.clear(caption);
    await user.paste('Dance #fanout');
    await user.click(publish);
    expect(api.publishNow).toHaveBeenCalledWith({
      video_id: video.id,
      account_ids: [tiktokAccount.id],
      text: 'Dance #fanout',
      alt: null,
      title: null,
      privacy: null,
      made_for_kids: null,
    });
  });

  it('enforces Instagram caption and hashtag limits', async () => {
    api.listAccounts.mockResolvedValue([instagramAccount]);
    const user = userEvent.setup();
    render(<ComposePage onPublished={vi.fn()} />);
    await user.selectOptions(await screen.findByLabelText(/^video$/i), video.id);
    await user.click(screen.getByRole('checkbox', { name: /@me.reels/ }));
    const caption = screen.getByLabelText(/caption/i);
    const publish = screen.getByRole('button', { name: /publish now/i });
    await user.click(caption);
    await user.paste(Array.from({ length: 31 }, (_, i) => `#t${i}`).join(' '));
    expect(screen.getByText('31 / 30 hashtags')).toHaveClass('over');
    expect(publish).toBeDisabled();
    await user.clear(caption);
    await user.paste('x'.repeat(2201));
    expect(screen.getByText('2201 / 2200')).toHaveClass('over');
    expect(publish).toBeDisabled();
    await user.clear(caption);
    await user.paste('x'.repeat(2200));
    expect(publish).toBeEnabled();
  });
});
