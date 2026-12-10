import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { blueskyAccount } from '../test/fixtures';

const api = {
  keychainStatus: vi.fn(),
  listAccounts: vi.fn(),
  connectBluesky: vi.fn(),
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
});

describe('AccountsPage', () => {
  it('lists connected accounts and flags ones that need a reconnect', async () => {
    api.listAccounts.mockResolvedValue([
      blueskyAccount,
      { ...blueskyAccount, id: '01930000-0000-7000-8000-0000000000a2', handle: 'bob.test', status: 'needs_reauth' },
    ]);
    render(<AccountsPage />);
    expect(await screen.findByText('@alice.test')).toBeInTheDocument();
    expect(screen.getByText('@bob.test').closest('li')).toHaveTextContent(/reconnect needed/i);
  });

  it('shows an empty state', async () => {
    render(<AccountsPage />);
    expect(await screen.findByText(/no accounts connected yet/i)).toBeInTheDocument();
  });

  it('connects a Bluesky account and offers cancel while waiting', async () => {
    let finish: (v: unknown) => void = () => {};
    api.connectBluesky.mockReturnValue(new Promise((r) => (finish = r)));
    const user = userEvent.setup();
    render(<AccountsPage />);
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
    render(<AccountsPage />);
    expect(await screen.findByRole('button', { name: /^connect$/i })).toBeDisabled();
  });

  it('reports connect errors but treats cancel quietly', async () => {
    const user = userEvent.setup();
    api.connectBluesky.mockRejectedValueOnce(new IpcError('network', 'Could not reach bsky.social.'));
    render(<AccountsPage />);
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
    render(<AccountsPage />);
    await user.type(await screen.findByLabelText(/bluesky handle/i), 'alice.test');
    expect(screen.getByRole('button', { name: /^connect$/i })).toBeDisabled();
    expect(screen.getByRole('alert')).toHaveTextContent(/keychain/i);
  });

  it('disconnects an account', async () => {
    api.listAccounts.mockResolvedValue([blueskyAccount]);
    const user = userEvent.setup();
    render(<AccountsPage />);
    await user.click(await screen.findByRole('button', { name: /disconnect @alice.test/i }));
    expect(api.disconnectAccount).toHaveBeenCalledWith(blueskyAccount.id);
    await waitFor(() => expect(screen.queryByText('@alice.test')).not.toBeInTheDocument());
  });

  it('shows load and disconnect failures', async () => {
    api.listAccounts.mockRejectedValueOnce(new IpcError('internal', 'boom'));
    const { unmount } = render(<AccountsPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent('boom');
    unmount();
    api.listAccounts.mockResolvedValue([blueskyAccount]);
    api.disconnectAccount.mockRejectedValue(new IpcError('keychain_unavailable', 'no keychain'));
    const user = userEvent.setup();
    render(<AccountsPage />);
    await user.click(await screen.findByRole('button', { name: /disconnect @alice.test/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent('no keychain');
  });
});
