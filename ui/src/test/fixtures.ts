import type { AppSettings, ClientCredential, PlatformInfo } from '../lib/ipc';

export const defaultSettings: AppSettings = {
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

const base = { verified_on: '2026-12-10' };
export const catalog: PlatformInfo[] = [
  { ...base, id: 'bluesky', label: 'Bluesky', verdict: 'full', summary: 'Free.', requires_client_id: false, requires_client_secret: false, requires_instance_url: false, redirect_mode: 'random' },
  { ...base, id: 'mastodon', label: 'Mastodon', verdict: 'full', summary: 'Server limits.', requires_client_id: false, requires_client_secret: false, requires_instance_url: true, redirect_mode: 'fixed' },
  { ...base, id: 'youtube', label: 'YouTube', verdict: 'full', summary: 'About 100 uploads per day.', requires_client_id: true, requires_client_secret: true, requires_instance_url: false, redirect_mode: 'random' },
  { ...base, id: 'linkedin', label: 'LinkedIn', verdict: 'limited', summary: 'Reconnect every 60 days.', requires_client_id: true, requires_client_secret: true, requires_instance_url: false, redirect_mode: 'fixed' },
  { ...base, id: 'x', label: 'X', verdict: 'manual_only', summary: 'No free API.', requires_client_id: false, requires_client_secret: false, requires_instance_url: false, redirect_mode: 'none' },
];

export const ytCredential: ClientCredential = {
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
