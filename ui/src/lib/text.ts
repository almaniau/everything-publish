import type { ConnectedAccount, PlatformId, Video } from './ipc';

/** Bluesky counts post length in graphemes (user-perceived characters). */
export const BLUESKY_MAX_GRAPHEMES = 300;

const segmenter = new Intl.Segmenter(undefined, { granularity: 'grapheme' });

export function graphemeCount(text: string): number {
  return Array.from(segmenter.segment(text)).length;
}

/** Handles are shown with exactly one leading @ (YouTube handles already have one). */
export function formatHandle(handle: string): string {
  return handle.startsWith('@') ? handle : `@${handle}`;
}

/** YouTube limits titles to 100 characters. */
export const YOUTUBE_MAX_TITLE = 100;
const SHORTS_MAX_MS = 180_000;

/**
 * Whether YouTube will treat the upload as a Short: vertical or square, and at most 3 minutes.
 * YouTube decides this itself; there is no API flag. `null` when the size is unknown.
 */
export function shortsNote(v: Pick<Video, 'width' | 'height' | 'duration_ms'>): string | null {
  if (!v.width || !v.height) return null;
  if (v.width > v.height) return 'This will be a regular video on YouTube: it is not vertical or square.';
  if (v.duration_ms !== null && v.duration_ms > SHORTS_MAX_MS)
    return 'This will be a regular video on YouTube: Shorts can be at most 3 minutes.';
  return 'This will be a YouTube Short.';
}

/** Instagram caption limits (characters counted as code points, like the core). */
export const INSTAGRAM_MAX_CAPTION = 2200;
export const INSTAGRAM_MAX_HASHTAGS = 30;

/** Words that start with # and have at least one more character. */
export function hashtagCount(text: string): number {
  return text.split(/\s+/).filter((w) => w.startsWith('#') && Array.from(w).length > 1).length;
}

/** Meta's redirect URL for a Meta app on the given port. */
export const META_DEFAULT_PORT = 53682;
export function metaRedirect(port: number | null = META_DEFAULT_PORT): string {
  return `http://localhost:${port ?? META_DEFAULT_PORT}/callback`;
}

/** Platforms whose developer app is saved under another platform. */
export const SIGNS_IN_THROUGH: Partial<Record<PlatformId, PlatformId>> = { instagram: 'facebook_page' };

/** Settings label for a developer-credential platform. */
export function credentialLabel(id: PlatformId, catalogLabel: string): string {
  return id === 'facebook_page' ? 'Meta (Facebook and Instagram)' : catalogLabel;
}

const REEL_MIN_MS = 3_000;
const REEL_MAX_MS = 90_000;

/**
 * Whether Facebook will post a Page Reel (vertical 9:16, at least 540 x 960, 3 to 90 seconds)
 * or a regular Page video. Mirrors `meta::facebook::kind_for`. `null` when the size is unknown.
 */
export function facebookNote(v: Pick<Video, 'width' | 'height' | 'duration_ms'>): string | null {
  if (!v.width || !v.height) return null;
  const nineSixteen = Math.abs(v.height / v.width - 16 / 9) < 0.02;
  const bigEnough = v.width >= 540 && v.height >= 960;
  const lengthOk = v.duration_ms !== null && v.duration_ms >= REEL_MIN_MS && v.duration_ms <= REEL_MAX_MS;
  return nineSixteen && bigEnough && lengthOk
    ? 'This will be a Facebook Reel.'
    : 'This will be a Facebook Page video: Reels must be vertical 9:16 and 3 to 90 seconds long.';
}

/** Facebook Pages go by their name; every other account by its handle. */
export function accountName(a: Pick<ConnectedAccount, 'platform' | 'handle'>): string {
  return a.platform === 'facebook_page' ? a.handle : formatHandle(a.handle);
}

/** Short platform names for Compose's account list. */
export const PLATFORM_SHORT: Partial<Record<PlatformId, string>> = {
  bluesky: 'Bluesky',
  youtube: 'YouTube',
  facebook_page: 'Facebook',
  instagram: 'Instagram',
};
