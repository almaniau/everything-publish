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

export const ErrorCodeSchema = z.enum(['not_found', 'conflict', 'invalid', 'keychain_unavailable', 'internal']);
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
};
