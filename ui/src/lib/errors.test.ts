import { describe, expect, it } from 'vitest';
import { errorMessage } from './errors';
import { IpcError } from './ipc';

describe('errorMessage', () => {
  it('passes IpcError messages through', () => {
    expect(errorMessage(new IpcError('invalid', 'client ID is required'))).toBe('client ID is required');
  });

  it('hides anything else', () => {
    expect(errorMessage(new Error('stack details'))).toBe('Something went wrong. Details are in the log file.');
    expect(errorMessage('raw')).toBe('Something went wrong. Details are in the log file.');
  });
});
