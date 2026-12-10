import { IpcError } from './ipc';

/** User-facing text for any thrown value. Only IpcError messages are shown verbatim. */
export function errorMessage(e: unknown): string {
  return e instanceof IpcError ? e.message : 'Something went wrong. Details are in the log file.';
}
