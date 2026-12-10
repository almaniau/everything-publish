import { describe, expect, it } from 'vitest';
import { BLUESKY_MAX_GRAPHEMES, graphemeCount } from './text';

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
