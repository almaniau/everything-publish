import { useEffect, useState, type FormEvent } from 'react';
import { errorMessage } from '../lib/errors';
import { api, MANUAL, type Job } from '../lib/ipc';
import { PLATFORM_SHORT, formatHandle } from '../lib/text';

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

const isManual = (j: Job) => MANUAL.includes(j.platform);
const waitingForYou = (j: Job) => isManual(j) && j.status === 'pending';
const postedByYou = (j: Job) => j.status === 'limited' && j.error_code === 'manual';
const tiktokDraft = (j: Job) => j.status === 'limited' && j.error_code === 'draft_inbox';

function statusText(j: Job): string {
  if (waitingForYou(j)) return 'Ready for you to post';
  if (postedByYou(j)) return 'Posted by you';
  if (tiktokDraft(j)) return 'Draft in your TikTok app';
  return STATUS_LABEL[j.status];
}

interface Handover {
  id: string;
  caption: string;
  copied: boolean;
}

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

  const [handover, setHandover] = useState<Handover | null>(null);
  const [marking, setMarking] = useState<string | null>(null);
  const [link, setLink] = useState('');

  // Copy first: the clipboard refuses writes once the browser takes focus.
  const postYourself = async (j: Job) => {
    setError(null);
    try {
      const { caption } = await api.manualCaption(j.id);
      let copied = true;
      try {
        await navigator.clipboard.writeText(caption);
      } catch {
        copied = false;
      }
      setHandover({ id: j.id, caption, copied });
      await api.startManualPost(j.id);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  // TikTok drafts arrive without a caption: copy it so it can be pasted in the TikTok app.
  const copyCaption = async (j: Job) => {
    setError(null);
    try {
      const { caption } = await api.manualCaption(j.id);
      let copied = true;
      try {
        await navigator.clipboard.writeText(caption);
      } catch {
        copied = false;
      }
      setHandover({ id: j.id, caption, copied });
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const confirmPosted = async (e: FormEvent, j: Job) => {
    e.preventDefault();
    setError(null);
    try {
      await api.markPosted(j.id, link.trim() || null);
      setMarking(null);
      setLink('');
      setHandover(null);
      setTick((t) => t + 1);
    } catch (err) {
      setError(errorMessage(err));
    }
  };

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
                    {statusText(j)}
                    {j.status === 'processing' && j.phase && <span className="hint"> · {PHASE_LABEL[j.phase]}</span>}
                    {j.status === 'processing' && j.progress_pct !== null && (
                      <progress max={100} value={j.progress_pct} aria-label="Progress" />
                    )}
                    {j.error_message && !postedByYou(j) && (
                      <span className={j.status === 'limited' ? 'hint block' : 'error-text'}>{j.error_message}</span>
                    )}
                  </td>
                  <td>
                    {(j.status === 'failed' || j.status === 'needs_reauth') && (
                      <button type="button" onClick={() => void act(() => api.retryJob(j.id))}>
                        Retry
                      </button>
                    )}
                    {tiktokDraft(j) && (
                      <div className="stack">
                        <button type="button" onClick={() => void copyCaption(j)}>
                          Copy caption
                        </button>
                        {handover?.id === j.id &&
                          (handover.copied ? (
                            <p className="hint">Caption copied. Paste it in TikTok on your phone.</p>
                          ) : (
                            <label className="hint">
                              Caption to copy
                              <textarea readOnly value={handover.caption} rows={3} />
                            </label>
                          ))}
                      </div>
                    )}
                    {j.remote_url && !tiktokDraft(j) && (
                      <button type="button" onClick={() => void act(() => api.openPost(j.id))}>
                        Open post
                      </button>
                    )}
                    {waitingForYou(j) && (
                      <div className="stack">
                        <div className="actions">
                          <button type="button" className="primary" onClick={() => void postYourself(j)}>
                            Post on {PLATFORM_SHORT[j.platform] ?? j.platform}
                          </button>
                          {marking !== j.id && (
                            <button type="button" onClick={() => setMarking(j.id)}>
                              Mark as posted
                            </button>
                          )}
                        </div>
                        {handover?.id === j.id && (
                          <div className="hint">
                            {handover.copied ? (
                              <p>Caption copied.</p>
                            ) : (
                              <label>
                                Caption to copy
                                <textarea readOnly value={handover.caption} rows={3} />
                              </label>
                            )}
                            <p>
                              Instagram is open in your browser and the video is shown in File Explorer. On Instagram,
                              click Create (+), drag the video in, paste the caption (Ctrl+V), and click Share. Then
                              come back and click Mark as posted.
                            </p>
                          </div>
                        )}
                        {marking === j.id && (
                          <form className="inline-form" onSubmit={(e) => void confirmPosted(e, j)}>
                            <label>
                              Link to your post (optional)
                              <input
                                value={link}
                                onChange={(e) => setLink(e.target.value)}
                                placeholder="https://www.instagram.com/reel/..."
                                autoComplete="off"
                                spellCheck={false}
                              />
                            </label>
                            <button type="submit">Confirm</button>
                            <button type="button" onClick={() => setMarking(null)}>
                              Cancel
                            </button>
                          </form>
                        )}
                      </div>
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
