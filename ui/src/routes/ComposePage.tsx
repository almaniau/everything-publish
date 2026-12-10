import { useEffect, useState, type FormEvent } from 'react';
import { errorMessage } from '../lib/errors';
import { api, type ConnectedAccount, type Video } from '../lib/ipc';
import { BLUESKY_MAX_GRAPHEMES, graphemeCount } from '../lib/text';

function describe(v: Video): string {
  const parts: string[] = [];
  if (v.width && v.height) parts.push(`${v.width} × ${v.height}`);
  if (v.duration_ms !== null) parts.push(`${(v.duration_ms / 1000).toFixed(1)} s`);
  return parts.join(', ');
}

export function ComposePage({ onPublished }: { onPublished: () => void }) {
  const [videos, setVideos] = useState<Video[]>([]);
  const [accounts, setAccounts] = useState<ConnectedAccount[] | null>(null);
  const [videoId, setVideoId] = useState('');
  const [selected, setSelected] = useState<string[]>([]);
  const [text, setText] = useState('');
  const [alt, setAlt] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    Promise.all([api.listVideos(), api.listAccounts()])
      .then(([v, a]) => {
        if (cancelled) return;
        setVideos(v);
        setAccounts(a.filter((x) => x.platform === 'bluesky' && x.status === 'active'));
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(errorMessage(e));
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const choose = async () => {
    setError(null);
    try {
      const v = await api.chooseVideo();
      if (!v) return;
      setVideos((prev) => [v, ...prev.filter((x) => x.id !== v.id)]);
      setVideoId(v.id);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const toggle = (id: string) =>
    setSelected((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));

  const count = graphemeCount(text);
  const over = count > BLUESKY_MAX_GRAPHEMES;
  const canPublish = videoId !== '' && selected.length > 0 && !over && !busy;
  const current = videos.find((v) => v.id === videoId);

  const publish = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      await api.publishNow({ video_id: videoId, account_ids: selected, text, alt: alt.trim() || null });
      onPublished();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form className="stack" onSubmit={(e) => void publish(e)}>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      <section aria-labelledby="video-heading">
        <h2 id="video-heading">Source video</h2>
        <div className="inline-form">
          <label>
            Video
            <select value={videoId} onChange={(e) => setVideoId(e.target.value)}>
              <option value="">Select a video</option>
              {videos.map((v) => (
                <option key={v.id} value={v.id}>
                  {v.file_name}
                </option>
              ))}
            </select>
          </label>
          <button type="button" onClick={() => void choose()}>
            Choose video…
          </button>
        </div>
        {current && <p className="hint">{describe(current)}</p>}
      </section>
      <section aria-labelledby="post-heading">
        <h2 id="post-heading">Post</h2>
        <label>
          Post text
          <textarea value={text} onChange={(e) => setText(e.target.value)} rows={4} />
        </label>
        <p className={over ? 'counter over' : 'counter'}>
          {count} / {BLUESKY_MAX_GRAPHEMES}
        </p>
        <label>
          Alt text (describes the video for screen readers)
          <textarea value={alt} onChange={(e) => setAlt(e.target.value)} rows={2} />
        </label>
      </section>
      <section aria-labelledby="targets-heading">
        <h2 id="targets-heading">Publish to</h2>
        {accounts !== null && accounts.length === 0 ? (
          <p className="hint">Connect a Bluesky account on the Accounts page first.</p>
        ) : (
          (accounts ?? []).map((a) => (
            <label key={a.id} className="check">
              <input type="checkbox" checked={selected.includes(a.id)} onChange={() => toggle(a.id)} />@{a.handle}
            </label>
          ))
        )}
      </section>
      <div>
        <button type="submit" className="primary" disabled={!canPublish}>
          Publish now
        </button>
      </div>
    </form>
  );
}
