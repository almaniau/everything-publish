import { describe, expect, it } from 'vitest';
import { BLUESKY_MAX_GRAPHEMES, YOUTUBE_MAX_TITLE, formatHandle, graphemeCount, shortsNote } from './text';
import { landscape, video } from '../test/fixtures';

describe('graphemeCount', () => {
  it('counts user-perceived characters like Bluesky does', () => {
    expect(graphemeCount('')).toBe(0);
    expect(graphemeCount('abc')).toBe(3);
    expect(graphemeCount('👍🏽')).toBe(1);
    expect(graphemeCount('👨‍👩‍👧')).toBe(1);
    expect(graphemeCount('é')).toBe(1);
    expect(BLUESKY_MAX_GRAPHEMES).toBe(300);
  });
});

describe('formatHandle', () => {
  it('adds one @ and never two', () => {
    expect(formatHandle('alice.test')).toBe('@alice.test');
    expect(formatHandle('@mine')).toBe('@mine');
  });
});

describe('shortsNote', () => {
  it('says when a video will be a YouTube Short and why not otherwise', () => {
    expect(YOUTUBE_MAX_TITLE).toBe(100);
    expect(shortsNote(video)).toMatch(/will be a youtube short/i);
    expect(shortsNote({ ...video, width: 1080, height: 1080 })).toMatch(/will be a youtube short/i);
    expect(shortsNote(landscape)).toMatch(/regular video.*not vertical/i);
    expect(shortsNote({ ...video, duration_ms: 181_000 })).toMatch(/regular video.*3 minutes/i);
    expect(shortsNote({ ...video, width: null, height: null })).toBeNull();
  });
});

describe('Meta helpers', () => {
  it('counts Instagram hashtags the way the core does', async () => {
    const { hashtagCount } = await import('./text');
    expect(hashtagCount('#a #b # c#d #')).toBe(2);
    expect(hashtagCount('')).toBe(0);
  });

  it('says whether Facebook will post a Reel or a Page video', async () => {
    const { facebookNote } = await import('./text');
    expect(facebookNote({ width: 1080, height: 1920, duration_ms: 20_000 })).toMatch(/facebook reel/i);
    expect(facebookNote({ width: 1920, height: 1080, duration_ms: 20_000 })).toMatch(/page video/i);
    expect(facebookNote({ width: 1080, height: 1920, duration_ms: 120_000 })).toMatch(/page video/i);
    expect(facebookNote({ width: 1080, height: 1920, duration_ms: 2_000 })).toMatch(/page video/i);
    expect(facebookNote({ width: 360, height: 640, duration_ms: 20_000 })).toMatch(/page video/i);
    expect(facebookNote({ width: 1080, height: 1920, duration_ms: null })).toMatch(/page video/i);
    expect(facebookNote({ width: null, height: null, duration_ms: 20_000 })).toBeNull();
  });

  it('shows Facebook Pages by name and everyone else by handle', async () => {
    const { accountName } = await import('./text');
    expect(accountName({ platform: 'facebook_page', handle: 'My Page' })).toBe('My Page');
    expect(accountName({ platform: 'instagram', handle: 'me.reels' })).toBe('@me.reels');
    expect(accountName({ platform: 'youtube', handle: '@mine' })).toBe('@mine');
  });
});
