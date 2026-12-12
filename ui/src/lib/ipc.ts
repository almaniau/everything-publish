// Typed, validated bridge to the Rust core. Every response is parsed with a
// strict schema, so an unexpected field (for example a secret) fails loudly
// instead of reaching the UI.
import { invoke } from '@tauri-apps/api/core';
import { z } from 'zod';

export const PLATFORM_IDS = [
  'bluesky',
  'mastodon',
  'youtube',
  'facebook_page',
  'instagram',
  'tiktok',
  'linkedin',
  'x',
] as const;
export const PlatformIdSchema = z.enum(PLATFORM_IDS);
export type PlatformId = z.infer<typeof PlatformIdSchema>;

export const ErrorCodeSchema = z.enum([
  'not_found',
  'conflict',
  'invalid',
  'keychain_unavailable',
  'network',
  'remote',
  'canceled',
  'internal',
]);
export type ErrorCode = z.infer<typeof ErrorCodeSchema>;

const ApiErrorSchema = z.object({ code: ErrorCodeSchema, message: z.string() });

export class IpcError extends Error {
  readonly code: ErrorCode;
  constructor(code: ErrorCode, message: string) {
    super(message);
    this.name = 'IpcError';
    this.code = code;
  }
}

const RedirectModeSchema = z.enum(['random', 'fixed', 'none']);
export type RedirectMode = z.infer<typeof RedirectModeSchema>;

export const AppSettingsSchema = z.strictObject({
  catchup_policy: z.enum(['ask', 'publish_now', 'skip_if_late']),
  catchup_skip_hours: z.number().int(),
  tray_mode: z.boolean(),
  launch_at_login: z.boolean(),
  keep_awake_during_upload: z.boolean(),
  ffmpeg_source: z.enum(['auto', 'bundled', 'system', 'custom']),
  ffmpeg_path: z.string().nullable(),
  renditions_dir: z.string().nullable(),
  rendition_retention_days: z.number().int(),
  max_upload_concurrency: z.number().int(),
  max_transcode_concurrency: z.number().int(),
  log_level: z.enum(['error', 'warn', 'info', 'debug', 'trace']),
});
export type AppSettings = z.infer<typeof AppSettingsSchema>;

export const ClientCredentialSchema = z.strictObject({
  id: z.uuid(),
  platform: PlatformIdSchema,
  client_id: z.string(),
  has_secret: z.boolean(),
  redirect_mode: RedirectModeSchema,
  redirect_port: z.number().int().nullable(),
  instance_url: z.string().nullable(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type ClientCredential = z.infer<typeof ClientCredentialSchema>;

export const PlatformInfoSchema = z.strictObject({
  id: PlatformIdSchema,
  label: z.string(),
  verdict: z.enum(['full', 'limited', 'manual_only']),
  summary: z.string(),
  requires_client_id: z.boolean(),
  requires_client_secret: z.boolean(),
  requires_instance_url: z.boolean(),
  redirect_mode: RedirectModeSchema,
  verified_on: z.string(),
});
export type PlatformInfo = z.infer<typeof PlatformInfoSchema>;

export const KeychainStatusSchema = z.strictObject({ available: z.boolean(), message: z.string().nullable() });
export type KeychainStatus = z.infer<typeof KeychainStatusSchema>;

/** Which sign-ins are built into this copy of Fanout (no developer setup needed). */
export const SignInSetupSchema = z.strictObject({ youtube: z.boolean(), tiktok: z.boolean() });
export type SignInSetup = z.infer<typeof SignInSetupSchema>;

export const ConnectedAccountSchema = z.strictObject({
  id: z.uuid(),
  platform: PlatformIdSchema,
  credential_id: z.uuid().nullable(),
  remote_account_id: z.string(),
  handle: z.string(),
  display_name: z.string().nullable(),
  server_url: z.string().nullable(),
  scopes_granted: z.array(z.string()),
  access_expires_at: z.string().nullable(),
  refresh_expires_at: z.string().nullable(),
  status: z.enum(['active', 'needs_reauth', 'disconnected']),
  created_at: z.string(),
  updated_at: z.string(),
});
export type ConnectedAccount = z.infer<typeof ConnectedAccountSchema>;

const optInt = z.number().int().nonnegative().nullable();

export const VideoSchema = z.strictObject({
  id: z.uuid(),
  source_path: z.string(),
  file_name: z.string(),
  size_bytes: z.number().int().nonnegative(),
  duration_ms: optInt,
  width: optInt,
  height: optInt,
  fps: z.number().nullable(),
  vcodec: z.string().nullable(),
  acodec: z.string().nullable(),
  title: z.string(),
  description: z.string(),
  hashtags: z.array(z.string()),
  created_at: z.string(),
});
export type Video = z.infer<typeof VideoSchema>;

export const JobStatusSchema = z.enum([
  'scheduled',
  'pending',
  'processing',
  'published',
  'limited',
  'failed',
  'needs_reauth',
  'canceled',
]);
export type JobStatus = z.infer<typeof JobStatusSchema>;

export const JobSchema = z.strictObject({
  id: z.uuid(),
  batch_id: z.uuid(),
  video_id: z.uuid(),
  account_id: z.uuid(),
  platform: PlatformIdSchema,
  account_handle: z.string(),
  video_title: z.string(),
  status: JobStatusSchema,
  phase: z.enum(['transcoding', 'uploading', 'remote_processing', 'publishing']).nullable(),
  progress_pct: z.number().int().min(0).max(100).nullable(),
  attempt: z.number().int().nonnegative(),
  remote_id: z.string().nullable(),
  remote_url: z.string().nullable(),
  error_code: z.string().nullable(),
  error_message: z.string().nullable(),
  created_at: z.string(),
  updated_at: z.string(),
  published_at: z.string().nullable(),
});
export type Job = z.infer<typeof JobSchema>;

export const PRIVACY_OPTIONS = ['public', 'unlisted', 'private'] as const;
export type Privacy = (typeof PRIVACY_OPTIONS)[number];

/** Platforms Fanout can publish to today (mirrors `adapters::registry::can_publish`). */
export const PUBLISHABLE: readonly PlatformId[] = ['bluesky', 'youtube', 'tiktok', 'instagram'];

/** Platforms the user posts to themselves (mirrors `adapters::registry::is_manual`). */
export const MANUAL: readonly PlatformId[] = ['instagram', 'x'];

const ManualPostSchema = z.strictObject({ caption: z.string() });

export interface PublishInput {
  video_id: string;
  account_ids: string[];
  text: string;
  alt: string | null;
  /** YouTube only. */
  title: string | null;
  privacy: Privacy | null;
  made_for_kids: boolean | null;
}

export interface CredentialInput {
  platform: PlatformId;
  client_id: string;
  client_secret: string | null;
  redirect_port: number | null;
  instance_url: string | null;
}

async function call<S extends z.ZodType>(
  command: string,
  schema: S,
  args?: Record<string, unknown>,
): Promise<z.infer<S>> {
  let raw: unknown;
  try {
    raw = await invoke(command, args);
  } catch (e) {
    const structured = ApiErrorSchema.safeParse(e);
    if (structured.success) throw new IpcError(structured.data.code, structured.data.message);
    throw new IpcError('internal', typeof e === 'string' ? e : 'Unexpected error');
  }
  const parsed = schema.safeParse(raw);
  if (!parsed.success) throw new IpcError('internal', `Unexpected response from ${command}`);
  return parsed.data;
}

export const api = {
  keychainStatus: () => call('keychain_status', KeychainStatusSchema),
  platformCatalog: () => call('platform_catalog', z.array(PlatformInfoSchema)),
  getSettings: () => call('get_settings', AppSettingsSchema),
  saveSettings: (settings: AppSettings) => call('save_settings', AppSettingsSchema, { settings }),
  listCredentials: () => call('list_credentials', z.array(ClientCredentialSchema)),
  createCredential: (input: CredentialInput) => call('create_credential', ClientCredentialSchema, { input }),
  setCredentialSecret: (id: string, secret: string | null) =>
    call('set_credential_secret', ClientCredentialSchema, { id, secret }),
  deleteCredential: async (id: string): Promise<void> => {
    await call('delete_credential', z.null(), { id });
  },
  listAccounts: () => call('list_accounts', z.array(ConnectedAccountSchema)),
  connectBluesky: (handle: string) => call('connect_bluesky', ConnectedAccountSchema, { handle }),
  /** `null` uses your own saved Google client, else the sign-in built into this copy of Fanout. */
  connectYoutube: (credentialId: string | null) => call('connect_youtube', ConnectedAccountSchema, { credentialId }),
  /** `null` uses your own saved TikTok client, else the sign-in built into this copy of Fanout. */
  connectTiktok: (credentialId: string | null) => call('connect_tiktok', ConnectedAccountSchema, { credentialId }),
  signInSetup: () => call('sign_in_setup', SignInSetupSchema),
  /** Instagram is added by username: no sign-in, nothing in the keychain. */
  addManualAccount: (platform: PlatformId, handle: string) =>
    call('add_manual_account', ConnectedAccountSchema, { platform, handle }),
  cancelConnect: async (): Promise<void> => {
    await call('cancel_connect', z.null());
  },
  disconnectAccount: async (id: string): Promise<void> => {
    await call('disconnect_account', z.null(), { id });
  },
  chooseVideo: () => call('choose_video', VideoSchema.nullable()),
  listVideos: () => call('list_videos', z.array(VideoSchema)),
  publishNow: (input: PublishInput) => call('publish_now', z.array(JobSchema), { input }),
  listJobs: () => call('list_jobs', z.array(JobSchema)),
  retryJob: (id: string) => call('retry_job', JobSchema, { id }),
  openPost: async (id: string): Promise<void> => {
    await call('open_post', z.null(), { id });
  },
  manualCaption: (id: string) => call('manual_caption', ManualPostSchema, { id }),
  /** Opens Instagram in the browser and shows the video file in Explorer. */
  startManualPost: async (id: string): Promise<void> => {
    await call('start_manual_post', z.null(), { id });
  },
  markPosted: (id: string, url: string | null) => call('mark_posted', JobSchema, { id, url }),
};
