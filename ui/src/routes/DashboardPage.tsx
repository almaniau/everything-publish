import { useEffect, useState } from 'react';
import { errorMessage } from '../lib/errors';
import { api, type Job } from '../lib/ipc';
import { formatHandle } from '../lib/text';

const STATUS_LABEL: Record<Job['status'], string> = {
  scheduled: 'Scheduled',
  pending: 'Waiting',
  processing: 'Working',
  published: 'Published',
  limited: 'Published with limits',
  failed: 'Failed',
  needs_reauth: 'Reconnect needed',
  canceled: 'Canceled',
};

const PHASE_LABEL: Record<NonNullable<Job['phase']>, string> = {
  transcoding: 'Converting',
  uploading: 'Uploading',
  remote_processing: 'Processing',
  publishing: 'Posting',
};

export function DashboardPage({ pollMs = 2000 }: { pollMs?: number }) {
  const [jobs, setJobs] = useState<Job[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  // Bumped after an action so the list reloads at once instead of at the next poll.
  const [tick, setTick] = useState(0);

  useEffect(() => {
    let cancelled = false;
    const load = () =>
      api
        .listJobs()
        .then((list) => {
          if (!cancelled) setJobs(list);
        })
        .catch((e: unknown) => {
          if (!cancelled) setError(errorMessage(e));
        });
    void load();
    const timer = setInterval(() => void load(), pollMs);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [pollMs, tick]);

  const act = async (f: () => Promise<unknown>) => {
    setError(null);
    try {
      await f();
      setTick((t) => t + 1);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  return (
    <div className="stack">
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      <section aria-labelledby="jobs-heading">
        <h2 id="jobs-heading">Posts</h2>
        {jobs !== null && jobs.length === 0 && <p className="hint">No posts yet.</p>}
        {jobs !== null && jobs.length > 0 && (
          <table className="jobs">
            <thead>
              <tr>
                <th scope="col">Video</th>
                <th scope="col">Account</th>
                <th scope="col">Status</th>
                <th scope="col">Actions</th>
              </tr>
            </thead>
            <tbody>
              {jobs.map((j) => (
                <tr key={j.id}>
                  <td>{j.video_title}</td>
                  <td>{formatHandle(j.account_handle)}</td>
                  <td>
                    {STATUS_LABEL[j.status]}
                    {j.status === 'processing' && j.phase && <span className="hint"> · {PHASE_LABEL[j.phase]}</span>}
                    {j.status === 'processing' && j.progress_pct !== null && (
                      <progress max={100} value={j.progress_pct} aria-label="Progress" />
                    )}
                    {j.error_message && (
                      <span className={j.status === 'limited' ? 'hint block' : 'error-text'}>{j.error_message}</span>
                    )}
                  </td>
                  <td>
                    {(j.status === 'failed' || j.status === 'needs_reauth') && (
                      <button type="button" onClick={() => void act(() => api.retryJob(j.id))}>
                        Retry
                      </button>
                    )}
                    {j.remote_url && (
                      <button type="button" onClick={() => void act(() => api.openPost(j.id))}>
                        Open post
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
    </div>
  );
}
