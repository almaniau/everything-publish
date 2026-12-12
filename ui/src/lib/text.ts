import type { PlatformId, Video } from './ipc';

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

/** TikTok caption limit (UTF-16 units, like the core). */
export const TIKTOK_MAX_CAPTION = 2200;

/** Words that start with # and have at least one more character. */
export function hashtagCount(text: string): number {
  return text.split(/\s+/).filter((w) => w.startsWith('#') && Array.from(w).length > 1).length;
}

/** Short platform names for Compose's account list. */
export const PLATFORM_SHORT: Partial<Record<PlatformId, string>> = {
  bluesky: 'Bluesky',
  youtube: 'YouTube',
  tiktok: 'TikTok',
  instagram: 'Instagram',
};
