import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { IpcError } from '../lib/ipc';
import { catalog, metaCredential, ytCredential } from '../test/fixtures';
import { CredentialsPanel, type CredentialsPanelProps } from './CredentialsPanel';

function setup(overrides: Partial<CredentialsPanelProps> = {}) {
  const props: CredentialsPanelProps = {
    catalog,
    credentials: [],
    keychainAvailable: true,
    onCreate: vi.fn(() => Promise.resolve()),
    onDelete: vi.fn(() => Promise.resolve()),
    ...overrides,
  };
  render(<CredentialsPanel {...props} />);
  return { props, user: userEvent.setup() };
}

describe('CredentialsPanel', () => {
  it('offers only platforms that take developer credentials', () => {
    setup();
    const options = within(screen.getByLabelText(/platform/i)).getAllByRole('option').map((o) => o.textContent);
    expect(options).toEqual(['Mastodon', 'YouTube', 'Meta (Facebook and Instagram)', 'LinkedIn']);
  });

  it('shows the free-tier summary for the selected platform', async () => {
    const { user } = setup();
    await user.selectOptions(screen.getByLabelText(/platform/i), 'youtube');
    expect(screen.getByText('About 100 uploads per day.')).toBeInTheDocument();
  });

  it('asks for a fixed port only when the platform needs one, and an instance URL only for Mastodon', async () => {
    const { user } = setup();
    await user.selectOptions(screen.getByLabelText(/platform/i), 'youtube');
    expect(screen.queryByLabelText(/redirect port/i)).not.toBeInTheDocument();
    expect(screen.queryByLabelText(/server url/i)).not.toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText(/platform/i), 'linkedin');
    expect(screen.getByLabelText(/redirect port/i)).toHaveValue(53682);
    expect(screen.getByText('http://127.0.0.1:53682/callback')).toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText(/platform/i), 'mastodon');
    expect(screen.getByLabelText(/server url/i)).toBeInTheDocument();
  });

  it('submits trimmed input and clears the secret field on success', async () => {
    const { user, props } = setup();
    await user.selectOptions(screen.getByLabelText(/platform/i), 'linkedin');
    await user.type(screen.getByLabelText(/client id/i), ' 86abc ');
    const secret = screen.getByLabelText(/client secret/i);
    expect(secret).toHaveAttribute('type', 'password');
    expect(secret).toHaveAttribute('autocomplete', 'off');
    await user.type(secret, 'shh');
    const port = screen.getByLabelText(/redirect port/i);
    await user.clear(port);
    await user.type(port, '50000');
    await user.click(screen.getByRole('button', { name: /save credentials/i }));
    expect(props.onCreate).toHaveBeenCalledWith({
      platform: 'linkedin',
      client_id: '86abc',
      client_secret: 'shh',
      redirect_port: 50000,
      instance_url: null,
    });
    expect(screen.getByLabelText(/client secret/i)).toHaveValue('');
    expect(screen.getByLabelText(/client id/i)).toHaveValue('');
  });

  it('sends Mastodon without a secret and with the server URL', async () => {
    const { user, props } = setup();
    await user.selectOptions(screen.getByLabelText(/platform/i), 'mastodon');
    await user.type(screen.getByLabelText(/client id/i), 'abc');
    await user.type(screen.getByLabelText(/server url/i), 'https://mastodon.social');
    await user.click(screen.getByRole('button', { name: /save credentials/i }));
    expect(props.onCreate).toHaveBeenCalledWith({
      platform: 'mastodon',
      client_id: 'abc',
      client_secret: null,
      redirect_port: 53682,
      instance_url: 'https://mastodon.social',
    });
  });

  it('keeps the form and shows the error when saving fails', async () => {
    const onCreate = vi.fn(() => Promise.reject(new IpcError('conflict', 'developer credentials for youtube already exist')));
    const { user } = setup({ onCreate });
    await user.selectOptions(screen.getByLabelText(/platform/i), 'youtube');
    await user.type(screen.getByLabelText(/client id/i), 'abc');
    await user.type(screen.getByLabelText(/client secret/i), 's');
    await user.click(screen.getByRole('button', { name: /save credentials/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent('already exist');
    expect(screen.getByLabelText(/client id/i)).toHaveValue('abc');
  });

  it('disables saving when the keychain is unavailable', () => {
    setup({ keychainAvailable: false });
    expect(screen.getByRole('button', { name: /save credentials/i })).toBeDisabled();
  });

  it('lists saved credentials without revealing secrets and deletes after confirmation', async () => {
    const { user, props } = setup({ credentials: [ytCredential] });
    const row = screen.getByRole('row', { name: /youtube/i });
    expect(row).toHaveTextContent('abc.apps.googleusercontent.com');
    expect(row).toHaveTextContent(/stored in keychain/i);
    expect(row).toHaveTextContent(/any free port/i);
    await user.click(within(row).getByRole('button', { name: /delete/i }));
    expect(props.onDelete).not.toHaveBeenCalled();
    await user.click(within(row).getByRole('button', { name: /confirm delete/i }));
    expect(props.onDelete).toHaveBeenCalledWith(ytCredential.id);
  });

  it('describes fixed ports and missing secrets in the list', () => {
    setup({
      credentials: [
        { ...ytCredential, platform: 'mastodon', has_secret: false, redirect_mode: 'fixed', redirect_port: 53682, instance_url: 'https://mastodon.social' },
      ],
    });
    const row = screen.getByRole('row', { name: /mastodon/i });
    expect(row).toHaveTextContent('Port 53682');
    expect(row).toHaveTextContent(/no secret/i);
    expect(row).toHaveTextContent('https://mastodon.social');
  });

  it('shows delete failures', async () => {
    const onDelete = vi.fn(() => Promise.reject(new IpcError('conflict', 'used by 1 connected account(s)')));
    const { user } = setup({ credentials: [ytCredential], onDelete });
    await user.click(screen.getByRole('button', { name: /delete/i }));
    await user.click(screen.getByRole('button', { name: /confirm delete/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent('used by 1 connected account(s)');
  });

  it('sets up the Meta app with a localhost redirect on the fixed port', async () => {
    const { user, props } = setup();
    await user.selectOptions(screen.getByLabelText(/platform/i), 'facebook_page');
    expect(screen.getByLabelText(/redirect port/i)).toHaveValue(53682);
    expect(screen.getByText('http://localhost:53682/callback')).toBeInTheDocument();
    await user.type(screen.getByLabelText(/app id/i), '1234567890');
    await user.type(screen.getByLabelText(/app secret/i), 'shh');
    await user.click(screen.getByRole('button', { name: /save credentials/i }));
    expect(props.onCreate).toHaveBeenCalledWith({
      platform: 'facebook_page',
      client_id: '1234567890',
      client_secret: 'shh',
      redirect_port: 53682,
      instance_url: null,
    });
  });

  it('labels a saved Meta app for both Facebook and Instagram', () => {
    setup({ credentials: [metaCredential] });
    const table = screen.getByRole('table');
    expect(within(table).getByText('Meta (Facebook and Instagram)')).toBeInTheDocument();
  });
});
