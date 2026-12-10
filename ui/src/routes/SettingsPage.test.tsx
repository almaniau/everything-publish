import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { catalog, defaultSettings, ytCredential } from '../test/fixtures';

const api = {
  keychainStatus: vi.fn(),
  platformCatalog: vi.fn(),
  getSettings: vi.fn(),
  saveSettings: vi.fn(),
  listCredentials: vi.fn(),
  createCredential: vi.fn(),
  setCredentialSecret: vi.fn(),
  deleteCredential: vi.fn(),
};
vi.mock('../lib/ipc', async (orig) => ({ ...(await orig<typeof import('../lib/ipc')>()), api }));

const { SettingsPage } = await import('./SettingsPage');
const { IpcError } = await import('../lib/ipc');

beforeEach(() => {
  Object.values(api).forEach((f) => f.mockReset());
  api.keychainStatus.mockResolvedValue({ available: true, message: null });
  api.platformCatalog.mockResolvedValue(catalog);
  api.getSettings.mockResolvedValue(defaultSettings);
  api.listCredentials.mockResolvedValue([]);
});

describe('SettingsPage', () => {
  it('loads everything and renders both sections', async () => {
    render(<SettingsPage />);
    expect(screen.getByText(/loading/i)).toBeInTheDocument();
    expect(await screen.findByRole('heading', { name: /general/i })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: /developer credentials/i })).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('shows the keychain banner when secrets cannot be stored', async () => {
    api.keychainStatus.mockResolvedValue({ available: false, message: 'no dbus' });
    render(<SettingsPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent('no dbus');
    expect(screen.getByRole('button', { name: /save credentials/i })).toBeDisabled();
  });

  it('adds a created credential to the list', async () => {
    api.createCredential.mockResolvedValue(ytCredential);
    const user = userEvent.setup();
    render(<SettingsPage />);
    await screen.findByRole('heading', { name: /developer credentials/i });
    await user.selectOptions(screen.getByLabelText(/platform/i), 'youtube');
    await user.type(screen.getByLabelText(/client id/i), 'abc');
    await user.type(screen.getByLabelText(/client secret/i), 's');
    await user.click(screen.getByRole('button', { name: /save credentials/i }));
    expect(await screen.findByRole('row', { name: /youtube/i })).toBeInTheDocument();
  });

  it('removes a deleted credential from the list', async () => {
    api.listCredentials.mockResolvedValue([ytCredential]);
    api.deleteCredential.mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<SettingsPage />);
    await user.click(await screen.findByRole('button', { name: /delete/i }));
    await user.click(screen.getByRole('button', { name: /confirm delete/i }));
    expect(api.deleteCredential).toHaveBeenCalledWith(ytCredential.id);
    expect(screen.queryByRole('row', { name: /youtube/i })).not.toBeInTheDocument();
  });

  it('saves settings through the API', async () => {
    api.saveSettings.mockImplementation((s) => Promise.resolve(s));
    const user = userEvent.setup();
    render(<SettingsPage />);
    await user.click(await screen.findByRole('button', { name: /save settings/i }));
    expect(api.saveSettings).toHaveBeenCalledWith(defaultSettings);
  });

  it('reports a load failure', async () => {
    api.getSettings.mockRejectedValue(new IpcError('internal', 'Something went wrong. Details are in the log file.'));
    render(<SettingsPage />);
    expect(await screen.findByRole('alert')).toHaveTextContent('Details are in the log file.');
  });
});
