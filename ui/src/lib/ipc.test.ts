import { beforeEach, describe, expect, it, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

const { api, IpcError } = await import('./ipc');

const settings = {
  catchup_policy: 'ask',
  catchup_skip_hours: 6,
  tray_mode: true,
  launch_at_login: false,
  keep_awake_during_upload: true,
  ffmpeg_source: 'auto',
  ffmpeg_path: null,
  renditions_dir: null,
  rendition_retention_days: 7,
  max_upload_concurrency: 3,
  max_transcode_concurrency: 1,
  log_level: 'info',
};

const credential = {
  id: '01930000-0000-7000-8000-000000000001',
  platform: 'youtube',
  client_id: 'abc.apps.googleusercontent.com',
  has_secret: true,
  redirect_mode: 'random',
  redirect_port: null,
  instance_url: null,
  created_at: '2026-12-10T20:00:00Z',
  updated_at: '2026-12-10T20:00:00Z',
};

beforeEach(() => {
  invoke.mockReset();
});

describe('ipc', () => {
  it('parses settings', async () => {
    invoke.mockResolvedValue(settings);
    await expect(api.getSettings()).resolves.toEqual(settings);
    expect(invoke).toHaveBeenCalledWith('get_settings', undefined);
  });

  it('sends settings under the settings key', async () => {
    invoke.mockResolvedValue(settings);
    await api.saveSettings(settings as never);
    expect(invoke).toHaveBeenCalledWith('save_settings', { settings });
  });

  it('parses credentials and rejects a response carrying extra fields', async () => {
    invoke.mockResolvedValue([credential]);
    await expect(api.listCredentials()).resolves.toEqual([credential]);
    invoke.mockResolvedValue([{ ...credential, client_secret: 'leak' }]);
    await expect(api.listCredentials()).rejects.toMatchObject({ code: 'internal' });
  });

  it('wraps create input and parses the result', async () => {
    invoke.mockResolvedValue(credential);
    const input = {
      platform: 'youtube' as const,
      client_id: 'abc',
      client_secret: 's',
      redirect_port: null,
      instance_url: null,
    };
    await expect(api.createCredential(input)).resolves.toEqual(credential);
    expect(invoke).toHaveBeenCalledWith('create_credential', { input });
  });

  it('passes null to clear a secret and ids for delete', async () => {
    invoke.mockResolvedValue({ ...credential, has_secret: false });
    await api.setCredentialSecret(credential.id, null);
    expect(invoke).toHaveBeenCalledWith('set_credential_secret', { id: credential.id, secret: null });
    invoke.mockResolvedValue(null);
    await expect(api.deleteCredential(credential.id)).resolves.toBeUndefined();
    expect(invoke).toHaveBeenLastCalledWith('delete_credential', { id: credential.id });
  });

  it('maps structured command errors to IpcError', async () => {
    invoke.mockRejectedValue({ code: 'keychain_unavailable', message: 'no keychain' });
    const err = await api.createCredential({
      platform: 'youtube',
      client_id: 'a',
      client_secret: null,
      redirect_port: null,
      instance_url: null,
    }).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(IpcError);
    expect(err).toMatchObject({ code: 'keychain_unavailable', message: 'no keychain' });
  });

  it('maps unstructured failures to internal errors', async () => {
    invoke.mockRejectedValue('command get_settings not allowed');
    await expect(api.getSettings()).rejects.toMatchObject({
      code: 'internal',
      message: 'command get_settings not allowed',
    });
    invoke.mockRejectedValue(new Error('boom'));
    await expect(api.getSettings()).rejects.toMatchObject({ code: 'internal', message: 'Unexpected error' });
  });

  it('parses keychain status and the platform catalog', async () => {
    invoke.mockResolvedValue({ available: false, message: 'no dbus' });
    await expect(api.keychainStatus()).resolves.toEqual({ available: false, message: 'no dbus' });
    const info = {
      id: 'x',
      label: 'X',
      verdict: 'manual_only',
      summary: 'manual',
      requires_client_id: false,
      requires_client_secret: false,
      requires_instance_url: false,
      redirect_mode: 'none',
      verified_on: '2026-12-10',
    };
    invoke.mockResolvedValue([info]);
    await expect(api.platformCatalog()).resolves.toEqual([info]);
    invoke.mockResolvedValue([{ ...info, verdict: 'great' }]);
    await expect(api.platformCatalog()).rejects.toMatchObject({ code: 'internal' });
  });
});
