import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  blueskyAccount,
  catalog,
  instagramAccount,
  tiktokAccount,
  ttCredential,
  youtubeAccount,
  ytCredential,
} from '../test/fixtures';

const api = {
  keychainStatus: vi.fn(),
  listAccounts: vi.fn(),
  connectBluesky: vi.fn(),
  connectYoutube: vi.fn(),
  connectTiktok: vi.fn(),
  signInSetup: vi.fn(),
  addManualAccount: vi.fn(),
  platformCatalog: vi.fn(),
  listCredentials: vi.fn(),
  cancelConnect: vi.fn(),
  disconnectAccount: vi.fn(),
};
vi.mock('../lib/ipc', async (orig) => ({ ...(await orig<typeof import('../lib/ipc')>()), api }));

const { AccountsPage } = await import('./AccountsPage');
const { IpcError } = await import('../lib/ipc');

beforeEach(() => {
  Object.values(api).forEach((f) => f.mockReset());
  api.keychainStatus.mockResolvedValue({ available: true, message: null });
  api.listAccounts.mockResolvedValue([]);
  api.cancelConnect.mockResolvedValue(undefined);
  api.disconnectAccount.mockResolvedValue(undefined);
  api.platformCatalog.mockResolvedValue(catalog);
  api.listCredentials.mockResolvedValue([ytCredential]);
  api.signInSetup.mockResolvedValue({ youtube: false, tiktok: false });
});

describe('AccountsPage', () => {
  it('lists connected accounts and flags ones that need a reconnect', async () => {
    api.listAccounts.mockResolvedValue([
      blueskyAccount,
      { ...blueskyAccount, id: '01930000-0000-7000-8000-0000000000a2', handle: 'bob.test', status: 'needs_reauth' },
    ]);
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    expect(await screen.findByText('@alice.test')).toBeInTheDocument();
    expect(screen.getByText('@bob.test').closest('li')).toHaveTextContent(/reconnect needed/i);
  });

  it('shows an empty state', async () => {
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    expect(await screen.findByText(/no accounts connected yet/i)).toBeInTheDocument();
  });

  it('connects a Bluesky account and offers cancel while waiting', async () => {
    let finish: (v: unknown) => void = () => {};
    api.connectBluesky.mockReturnValue(new Promise((r) => (finish = r)));
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    await user.type(await screen.findByLabelText(/bluesky handle/i), '  alice.test ');
    await user.click(screen.getByRole('button', { name: /^connect$/i }));
    expect(api.connectBluesky).toHaveBeenCalledWith('alice.test');
    expect(screen.getByText(/finish signing in in your browser/i)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: /cancel/i }));
    expect(api.cancelConnect).toHaveBeenCalled();
    finish(blueskyAccount);
    expect(await screen.findByText('@alice.test')).toBeInTheDocument();
    expect(screen.getByLabelText(/bluesky handle/i)).toHaveValue('');
  });

  it('requires a handle', async () => {
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    expect(await screen.findByRole('button', { name: /^connect$/i })).toBeDisabled();
  });

  it('reports connect errors but treats cancel quietly', async () => {
    const user = userEvent.setup();
    api.connectBluesky.mockRejectedValueOnce(new IpcError('network', 'Could not reach bsky.social.'));
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    await user.type(await screen.findByLabelText(/bluesky handle/i), 'alice.test');
    await user.click(screen.getByRole('button', { name: /^connect$/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Could not reach bsky.social.');
    api.connectBluesky.mockRejectedValueOnce(new IpcError('canceled', 'Sign-in was canceled.'));
    await user.click(screen.getByRole('button', { name: /^connect$/i }));
    await waitFor(() => expect(screen.queryByRole('alert')).not.toBeInTheDocument());
    expect(screen.getByText(/sign-in was canceled/i)).toBeInTheDocument();
  });

  it('disables connect without a keychain', async () => {
    api.keychainStatus.mockResolvedValue({ available: false, message: 'no dbus' });
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    await user.type(await screen.findByLabelText(/bluesky handle/i), 'alice.test');
    expect(screen.getByRole('button', { name: /^connect$/i })).toBeDisabled();
    expect(screen.getByRole('alert')).toHaveTextContent(/keychain/i);
  });

  it('disconnects an account', async () => {
    api.listAccounts.mockResolvedValue([blueskyAccount]);
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    await user.click(await screen.findByRole('button', { name: /disconnect @alice.test/i }));
    expect(api.disconnectAccount).toHaveBeenCalledWith(blueskyAccount.id);
    await waitFor(() => expect(screen.queryByText('@alice.test')).not.toBeInTheDocument());
  });

  it('shows load and disconnect failures', async () => {
    api.listAccounts.mockRejectedValueOnce(new IpcError('internal', 'boom'));
    const { unmount } = render(<AccountsPage onOpenSettings={vi.fn()} />);
    expect(await screen.findByRole('alert')).toHaveTextContent('boom');
    unmount();
    api.listAccounts.mockResolvedValue([blueskyAccount]);
    api.disconnectAccount.mockRejectedValue(new IpcError('keychain_unavailable', 'no keychain'));
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    await user.click(await screen.findByRole('button', { name: /disconnect @alice.test/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent('no keychain');
  });

  it('connects a YouTube channel with the Google credentials from Settings', async () => {
    api.connectYoutube.mockResolvedValue(youtubeAccount);
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    await user.click(await screen.findByRole('button', { name: /connect youtube/i }));
    expect(api.connectYoutube).toHaveBeenCalledWith(ytCredential.id);
    const row = (await screen.findByText('@mine')).closest('li');
    expect(row).toHaveTextContent('YouTube');
    expect(row).toHaveTextContent('My Channel');
    expect(row).not.toHaveTextContent('@@mine');
  });

  it('connects YouTube in one click when Google sign-in is built in', async () => {
    api.listCredentials.mockResolvedValue([]);
    api.signInSetup.mockResolvedValue({ youtube: true, tiktok: false });
    api.connectYoutube.mockResolvedValue(youtubeAccount);
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    const card = (await screen.findByRole('heading', { name: 'YouTube' })).closest('article') as HTMLElement;
    expect(within(card).getByText(/sign in with the google account that has your youtube channel/i)).toBeInTheDocument();
    expect(within(card).getByText(/advanced/i)).toHaveTextContent(/go to fanout/i);
    expect(within(card).queryByText(/oauth client/i)).not.toBeInTheDocument();
    await user.click(within(card).getByRole('button', { name: /connect youtube/i }));
    expect(api.connectYoutube).toHaveBeenCalledWith(null);
    expect(await screen.findByText('@mine')).toBeInTheDocument();
  });

  it('sends YouTube setup to Settings when no Google client is saved', async () => {
    api.listCredentials.mockResolvedValue([{ ...ytCredential, has_secret: false }]);
    const onOpenSettings = vi.fn();
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={onOpenSettings} />);
    expect(await screen.findByText(/add your google oauth client/i)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /connect youtube/i })).not.toBeInTheDocument();
    const card = screen.getByRole('heading', { name: 'YouTube' }).closest('article') as HTMLElement;
    await user.click(within(card).getByRole('button', { name: /open settings/i }));
    expect(onOpenSettings).toHaveBeenCalled();
  });

  it('reports YouTube sign-in errors', async () => {
    api.connectYoutube.mockRejectedValue(new IpcError('invalid', 'This Google account has no YouTube channel.'));
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    await user.click(await screen.findByRole('button', { name: /connect youtube/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent(/no youtube channel/i);
  });

  it('connects TikTok in one click when TikTok sign-in is built in', async () => {
    api.signInSetup.mockResolvedValue({ youtube: false, tiktok: true });
    api.connectTiktok.mockResolvedValue(tiktokAccount);
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    const card = (await screen.findByRole('heading', { name: 'TikTok' })).closest('article') as HTMLElement;
    expect(card).toHaveTextContent(/drafts/i);
    expect(card).toHaveTextContent(/phone/i);
    expect(card).not.toHaveTextContent(/coming soon/i);
    await user.click(within(card).getByRole('button', { name: /connect tiktok/i }));
    expect(api.connectTiktok).toHaveBeenCalledWith(null);
    const row = (await screen.findByText('@Ann Creates')).closest('li');
    expect(row).toHaveTextContent('TikTok');
  });

  it('connects TikTok with your own client from Settings', async () => {
    api.listCredentials.mockResolvedValue([ytCredential, ttCredential]);
    api.connectTiktok.mockResolvedValue(tiktokAccount);
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    await user.click(await screen.findByRole('button', { name: /connect tiktok/i }));
    expect(api.connectTiktok).toHaveBeenCalledWith(ttCredential.id);
  });

  it('sends TikTok setup to Settings when it is not built in and no client is saved', async () => {
    const onOpenSettings = vi.fn();
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={onOpenSettings} />);
    const card = (await screen.findByRole('heading', { name: 'TikTok' })).closest('article') as HTMLElement;
    expect(within(card).queryByRole('button', { name: /connect tiktok/i })).not.toBeInTheDocument();
    expect(card).toHaveTextContent(/tiktok client/i);
    await user.click(within(card).getByRole('button', { name: /open settings/i }));
    expect(onOpenSettings).toHaveBeenCalled();
  });

  it('lists the platforms that are not available yet', async () => {
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    const linkedin = (await screen.findByRole('heading', { name: 'LinkedIn' })).closest('article');
    expect(linkedin).toHaveTextContent(/coming soon/i);
    const x = screen.getByRole('heading', { name: 'X' }).closest('article');
    expect(x).toHaveTextContent(/assisted manual/i);
  });

  it('adds an Instagram account by username, with no sign-in', async () => {
    api.addManualAccount.mockResolvedValue(instagramAccount);
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    await user.type(await screen.findByLabelText(/instagram username/i), ' @me.reels ');
    await user.click(screen.getByRole('button', { name: /add instagram/i }));
    expect(api.addManualAccount).toHaveBeenCalledWith('instagram', '@me.reels');
    expect(screen.queryByText(/finish signing in/i)).not.toBeInTheDocument();
    const row = (await screen.findByText('@me.reels')).closest('li');
    expect(row).toHaveTextContent('Instagram');
    expect(screen.getByLabelText(/instagram username/i)).toHaveValue('');
  });

  it('explains Instagram needs no setup and works without the keychain', async () => {
    api.keychainStatus.mockResolvedValue({ available: false, message: 'no dbus' });
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    const card = (await screen.findByRole('heading', { name: 'Instagram' })).closest('article') as HTMLElement;
    expect(card).toHaveTextContent(/no setup/i);
    expect(card).not.toHaveTextContent(/coming soon/i);
    const add = within(card).getByRole('button', { name: /add instagram/i });
    expect(add).toBeDisabled();
    await user.type(within(card).getByLabelText(/instagram username/i), 'me.reels');
    expect(add).toBeEnabled();
  });

  it('reports Instagram username problems', async () => {
    api.addManualAccount.mockRejectedValue(new IpcError('invalid', 'Enter your Instagram username.'));
    const user = userEvent.setup();
    render(<AccountsPage onOpenSettings={vi.fn()} />);
    await user.type(await screen.findByLabelText(/instagram username/i), 'not valid!');
    await user.click(screen.getByRole('button', { name: /add instagram/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Enter your Instagram username.');
  });
});
