import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { IpcError } from '../lib/ipc';
import { defaultSettings } from '../test/fixtures';
import { SettingsForm } from './SettingsForm';

describe('SettingsForm', () => {
  it('shows current values', () => {
    render(<SettingsForm initial={defaultSettings} onSave={vi.fn()} />);
    expect(screen.getByLabelText(/missed posts/i)).toHaveValue('ask');
    expect(screen.getByLabelText(/keep running in the tray/i)).toBeChecked();
    expect(screen.getByLabelText(/launch at login/i)).not.toBeChecked();
    expect(screen.getByLabelText(/parallel uploads/i)).toHaveValue(3);
    expect(screen.queryByLabelText(/late by more than/i)).not.toBeInTheDocument();
    expect(screen.queryByLabelText(/ffmpeg path/i)).not.toBeInTheDocument();
  });

  it('reveals dependent fields', async () => {
    const user = userEvent.setup();
    render(<SettingsForm initial={defaultSettings} onSave={vi.fn()} />);
    await user.selectOptions(screen.getByLabelText(/missed posts/i), 'skip_if_late');
    expect(screen.getByLabelText(/late by more than/i)).toHaveValue(6);
    await user.selectOptions(screen.getByLabelText(/ffmpeg source/i), 'custom');
    expect(screen.getByLabelText(/ffmpeg path/i)).toHaveValue('');
  });

  it('saves edited values and confirms', async () => {
    const user = userEvent.setup();
    const onSave = vi.fn((s) => Promise.resolve(s));
    render(<SettingsForm initial={defaultSettings} onSave={onSave} />);
    await user.click(screen.getByLabelText(/launch at login/i));
    await user.click(screen.getByLabelText(/keep the computer awake/i));
    const uploads = screen.getByLabelText(/parallel uploads/i);
    await user.clear(uploads);
    await user.type(uploads, '2');
    await user.selectOptions(screen.getByLabelText(/ffmpeg source/i), 'custom');
    await user.type(screen.getByLabelText(/ffmpeg path/i), '/opt/ffmpeg');
    await user.selectOptions(screen.getByLabelText(/log detail/i), 'debug');
    await user.click(screen.getByRole('button', { name: /save settings/i }));
    expect(onSave).toHaveBeenCalledWith({
      ...defaultSettings,
      launch_at_login: true,
      keep_awake_during_upload: false,
      max_upload_concurrency: 2,
      ffmpeg_source: 'custom',
      ffmpeg_path: '/opt/ffmpeg',
      log_level: 'debug',
    });
    expect(await screen.findByRole('status')).toHaveTextContent(/saved/i);
  });

  it('clears the ffmpeg path when it is emptied', async () => {
    const user = userEvent.setup();
    const onSave = vi.fn((s) => Promise.resolve(s));
    render(<SettingsForm initial={{ ...defaultSettings, ffmpeg_source: 'custom', ffmpeg_path: '/x' }} onSave={onSave} />);
    await user.clear(screen.getByLabelText(/ffmpeg path/i));
    await user.click(screen.getByLabelText(/keep running in the tray/i));
    await user.click(screen.getByRole('button', { name: /save settings/i }));
    expect(onSave).toHaveBeenCalledWith(expect.objectContaining({ ffmpeg_path: null, tray_mode: false }));
  });

  it('shows the server validation message', async () => {
    const user = userEvent.setup();
    const onSave = vi.fn(() => Promise.reject(new IpcError('invalid', 'max_upload_concurrency must be between 1 and 8')));
    render(<SettingsForm initial={defaultSettings} onSave={onSave} />);
    await user.click(screen.getByRole('button', { name: /save settings/i }));
    expect(await screen.findByRole('alert')).toHaveTextContent('max_upload_concurrency must be between 1 and 8');
  });

  it('edits the remaining numeric fields', async () => {
    const user = userEvent.setup();
    const onSave = vi.fn((s) => Promise.resolve(s));
    render(<SettingsForm initial={{ ...defaultSettings, catchup_policy: 'skip_if_late' }} onSave={onSave} />);
    for (const [label, value] of [[/late by more than/i, '12'], [/parallel transcodes/i, '2'], [/keep renditions/i, '30']] as const) {
      const el = screen.getByLabelText(label);
      await user.clear(el);
      await user.type(el, value);
    }
    await user.click(screen.getByRole('button', { name: /save settings/i }));
    expect(onSave).toHaveBeenCalledWith(
      expect.objectContaining({ catchup_skip_hours: 12, max_transcode_concurrency: 2, rendition_retention_days: 30 }),
    );
  });
});
