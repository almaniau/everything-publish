import type { AppSettings, ClientCredential, ConnectedAccount, Job, PlatformInfo, Video } from '../lib/ipc';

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
  { ...base, id: 'tiktok', label: 'TikTok', verdict: 'limited', summary: 'Drafts go to your TikTok app.', requires_client_id: true, requires_client_secret: true, requires_instance_url: false, redirect_mode: 'random' },
  { ...base, id: 'linkedin', label: 'LinkedIn', verdict: 'limited', summary: 'Reconnect every 60 days.', requires_client_id: true, requires_client_secret: true, requires_instance_url: false, redirect_mode: 'fixed' },
  { ...base, id: 'instagram', label: 'Instagram', verdict: 'manual_only', summary: 'No setup.', requires_client_id: false, requires_client_secret: false, requires_instance_url: false, redirect_mode: 'none' },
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

export const blueskyAccount: ConnectedAccount = {
  id: '01930000-0000-7000-8000-0000000000a1',
  platform: 'bluesky',
  credential_id: null,
  remote_account_id: 'did:plc:alice123',
  handle: 'alice.test',
  display_name: null,
  server_url: 'https://pds.example',
  scopes_granted: ['atproto', 'transition:generic'],
  access_expires_at: '2026-12-10T21:00:00Z',
  refresh_expires_at: null,
  status: 'active',
  created_at: '2026-12-10T20:00:00Z',
  updated_at: '2026-12-10T20:00:00Z',
};

export const video: Video = {
  id: '01930000-0000-7000-8000-0000000000b1',
  source_path: '/home/me/clip.mp4',
  file_name: 'clip.mp4',
  size_bytes: 1_048_576,
  duration_ms: 12_500,
  width: 1080,
  height: 1920,
  fps: 30,
  vcodec: 'h264',
  acodec: 'aac',
  title: 'clip',
  description: '',
  hashtags: [],
  created_at: '2026-12-10T20:00:00Z',
};

export const job: Job = {
  id: '01930000-0000-7000-8000-0000000000c1',
  batch_id: '01930000-0000-7000-8000-0000000000c0',
  video_id: video.id,
  account_id: blueskyAccount.id,
  platform: 'bluesky',
  account_handle: 'alice.test',
  video_title: 'clip',
  status: 'processing',
  phase: 'uploading',
  progress_pct: 40,
  attempt: 1,
  remote_id: null,
  remote_url: null,
  error_code: null,
  error_message: null,
  created_at: '2026-12-10T20:00:00Z',
  updated_at: '2026-12-10T20:00:05Z',
  published_at: null,
};

export const youtubeAccount: ConnectedAccount = {
  ...blueskyAccount,
  id: '01930000-0000-7000-8000-0000000000a9',
  platform: 'youtube',
  credential_id: ytCredential.id,
  remote_account_id: 'UC123',
  handle: '@mine',
  display_name: 'My Channel',
  server_url: null,
  scopes_granted: ['https://www.googleapis.com/auth/youtube.upload'],
};

export const landscape: Video = {
  ...video,
  id: '01930000-0000-7000-8000-0000000000b9',
  file_name: 'wide.mp4',
  width: 1920,
  height: 1080,
};

export const instagramAccount: ConnectedAccount = {
  ...blueskyAccount,
  id: '01930000-0000-7000-8000-0000000000ab',
  platform: 'instagram',
  credential_id: null,
  remote_account_id: 'me.reels',
  handle: 'me.reels',
  display_name: null,
  server_url: null,
  scopes_granted: [],
  access_expires_at: null,
};

/** An Instagram job waiting for the user to post it. */
export const manualJob: Job = {
  ...job,
  id: '01930000-0000-7000-8000-0000000000c9',
  account_id: instagramAccount.id,
  platform: 'instagram',
  account_handle: 'me.reels',
  status: 'pending',
  phase: null,
  progress_pct: null,
};

export const ttCredential: ClientCredential = {
  ...ytCredential,
  id: '01930000-0000-7000-8000-000000000002',
  platform: 'tiktok',
  client_id: 'awclientkey',
};

export const tiktokAccount: ConnectedAccount = {
  ...blueskyAccount,
  id: '01930000-0000-7000-8000-0000000000ac',
  platform: 'tiktok',
  credential_id: ttCredential.id,
  remote_account_id: 'o-1',
  handle: 'Ann Creates',
  display_name: 'Ann Creates',
  server_url: null,
  scopes_granted: ['user.info.basic', 'video.upload'],
  access_expires_at: null,
};

/** A TikTok video sent to the inbox as a draft. */
export const tiktokDraftJob: Job = {
  ...job,
  id: '01930000-0000-7000-8000-0000000000ca',
  account_id: tiktokAccount.id,
  platform: 'tiktok',
  account_handle: 'Ann Creates',
  status: 'limited',
  phase: null,
  progress_pct: null,
  remote_id: 'v_inbox_file~1',
  remote_url: 'https://www.tiktok.com/',
  error_code: 'draft_inbox',
  error_message: 'Sent to your TikTok inbox as a draft. Open TikTok on your phone to finish posting.',
};
