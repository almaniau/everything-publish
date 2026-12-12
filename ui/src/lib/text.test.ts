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

describe('Instagram helpers', () => {
  it('counts Instagram hashtags the way the core does', async () => {
    const { hashtagCount } = await import('./text');
    expect(hashtagCount('#a #b # c#d #')).toBe(2);
    expect(hashtagCount('')).toBe(0);
  });
});
