import { useState, type FormEvent } from 'react';
import type { AppSettings } from '../lib/ipc';
import { errorMessage } from '../lib/errors';

export interface SettingsFormProps {
  initial: AppSettings;
  onSave: (settings: AppSettings) => Promise<AppSettings>;
}

type NumericKey =
  | 'catchup_skip_hours'
  | 'max_upload_concurrency'
  | 'max_transcode_concurrency'
  | 'rendition_retention_days';

const NUMERIC_KEYS: NumericKey[] = [
  'catchup_skip_hours',
  'max_upload_concurrency',
  'max_transcode_concurrency',
  'rendition_retention_days',
];

function numericDrafts(s: AppSettings): Record<NumericKey, string> {
  return Object.fromEntries(NUMERIC_KEYS.map((k) => [k, String(s[k])])) as Record<NumericKey, string>;
}

export function SettingsForm({ initial, onSave }: SettingsFormProps) {
  const [draft, setDraft] = useState<AppSettings>(initial);
  // Numbers are edited as text so a cleared field is not silently turned into 0.
  const [nums, setNums] = useState(() => numericDrafts(initial));
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const set = <K extends keyof AppSettings>(key: K, value: AppSettings[K]) => {
    setDraft((d) => ({ ...d, [key]: value }));
    setSaved(false);
  };
  const setNum = (key: NumericKey, value: string) => {
    setNums((n) => ({ ...n, [key]: value }));
    setSaved(false);
  };

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const next: AppSettings = { ...draft };
    for (const k of NUMERIC_KEYS) next[k] = Number(nums[k]);
    next.ffmpeg_path = next.ffmpeg_path?.trim() ? next.ffmpeg_path.trim() : null;
    try {
      const stored = await onSave(next);
      setDraft(stored);
      setNums(numericDrafts(stored));
      setSaved(true);
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const numberField = (key: NumericKey, label: string, min: number, max: number) => (
    <label className="field">
      <span>{label}</span>
      <input type="number" min={min} max={max} value={nums[key]} onChange={(e) => setNum(key, e.target.value)} />
    </label>
  );

  return (
    <form className="stack" onSubmit={submit} noValidate>
      <fieldset>
        <legend>Scheduling</legend>
        <label className="field">
          <span>What to do with missed posts</span>
          <select
            value={draft.catchup_policy}
            onChange={(e) => set('catchup_policy', e.target.value as AppSettings['catchup_policy'])}
          >
            <option value="ask">Ask me when Fanout starts</option>
            <option value="publish_now">Publish them right away</option>
            <option value="skip_if_late">Publish unless they are too late</option>
          </select>
        </label>
        {draft.catchup_policy === 'skip_if_late' &&
          numberField('catchup_skip_hours', 'Return to draft if late by more than (hours)', 1, 168)}
        <label className="check">
          <input type="checkbox" checked={draft.tray_mode} onChange={(e) => set('tray_mode', e.target.checked)} />
          <span>Keep running in the tray when the window is closed</span>
        </label>
        <label className="check">
          <input
            type="checkbox"
            checked={draft.launch_at_login}
            onChange={(e) => set('launch_at_login', e.target.checked)}
          />
          <span>Launch at login</span>
        </label>
        <label className="check">
          <input
            type="checkbox"
            checked={draft.keep_awake_during_upload}
            onChange={(e) => set('keep_awake_during_upload', e.target.checked)}
          />
          <span>Keep the computer awake during uploads</span>
        </label>
        <p className="hint">Scheduled posts only go out while Fanout is running and the computer is awake.</p>
      </fieldset>

      <fieldset>
        <legend>Processing</legend>
        {numberField('max_upload_concurrency', 'Parallel uploads', 1, 8)}
        {numberField('max_transcode_concurrency', 'Parallel transcodes', 1, 4)}
        {numberField('rendition_retention_days', 'Keep renditions for (days)', 0, 365)}
        <label className="field">
          <span>ffmpeg source</span>
          <select
            value={draft.ffmpeg_source}
            onChange={(e) => set('ffmpeg_source', e.target.value as AppSettings['ffmpeg_source'])}
          >
            <option value="auto">Detect automatically</option>
            <option value="bundled">Bundled with Fanout</option>
            <option value="system">From the system PATH</option>
            <option value="custom">Custom path</option>
          </select>
        </label>
        {draft.ffmpeg_source === 'custom' && (
          <label className="field">
            <span>ffmpeg path</span>
            <input
              type="text"
              value={draft.ffmpeg_path ?? ''}
              onChange={(e) => set('ffmpeg_path', e.target.value)}
              spellCheck={false}
            />
          </label>
        )}
        <label className="field">
          <span>Log detail</span>
          <select value={draft.log_level} onChange={(e) => set('log_level', e.target.value as AppSettings['log_level'])}>
            <option value="error">Errors only</option>
            <option value="warn">Warnings</option>
            <option value="info">Normal</option>
            <option value="debug">Debug</option>
            <option value="trace">Trace</option>
          </select>
        </label>
      </fieldset>

      <div className="actions">
        <button type="submit">Save settings</button>
        {saved && (
          <span role="status" className="ok">
            Settings saved.
          </span>
        )}
      </div>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </form>
  );
}
