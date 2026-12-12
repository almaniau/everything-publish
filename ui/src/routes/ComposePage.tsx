import { useEffect, useState, type FormEvent } from 'react';
import { errorMessage } from '../lib/errors';
import { api, PRIVACY_OPTIONS, PUBLISHABLE, type ConnectedAccount, type Privacy, type Video } from '../lib/ipc';
import {
  BLUESKY_MAX_GRAPHEMES,
  INSTAGRAM_MAX_CAPTION,
  INSTAGRAM_MAX_HASHTAGS,
  PLATFORM_SHORT,
  TIKTOK_MAX_CAPTION,
  YOUTUBE_MAX_TITLE,
  formatHandle,
  graphemeCount,
  hashtagCount,
  shortsNote,
} from '../lib/text';

function describe(v: Video): string {
  const parts: string[] = [];
  if (v.width && v.height) parts.push(`${v.width} × ${v.height}`);
  if (v.duration_ms !== null) parts.push(`${(v.duration_ms / 1000).toFixed(1)} s`);
  return parts.join(', ');
}

const PRIVACY_LABEL: Record<Privacy, string> = {
  public: 'Public',
  unlisted: 'Unlisted (anyone with the link)',
  private: 'Private (only you)',
};

export function ComposePage({ onPublished }: { onPublished: () => void }) {
  const [videos, setVideos] = useState<Video[]>([]);
  const [accounts, setAccounts] = useState<ConnectedAccount[] | null>(null);
  const [videoId, setVideoId] = useState('');
  const [selected, setSelected] = useState<string[]>([]);
  const [text, setText] = useState('');
  const [alt, setAlt] = useState('');
  const [title, setTitle] = useState('');
  const [privacy, setPrivacy] = useState<Privacy | ''>('');
  const [madeForKids, setMadeForKids] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    Promise.all([api.listVideos(), api.listAccounts()])
      .then(([v, a]) => {
        if (cancelled) return;
        setVideos(v);
        setAccounts(a.filter((x) => PUBLISHABLE.includes(x.platform) && x.status === 'active'));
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

  const targets = (accounts ?? []).filter((a) => selected.includes(a.id));
  const toBluesky = targets.some((a) => a.platform === 'bluesky');
  const toYoutube = targets.some((a) => a.platform === 'youtube');
  const toInstagram = targets.some((a) => a.platform === 'instagram');
  const toTiktok = targets.some((a) => a.platform === 'tiktok');
  const hasBluesky = (accounts ?? []).some((a) => a.platform === 'bluesky');

  const count = graphemeCount(text);
  const over = count > BLUESKY_MAX_GRAPHEMES;
  const titleCount = Array.from(title.trim()).length; // code points, as the core counts them
  const titleOver = titleCount > YOUTUBE_MAX_TITLE;
  const youtubeReady = !toYoutube || (title.trim() !== '' && !titleOver && privacy !== '' && madeForKids !== null);
  const captionCount = Array.from(text).length; // code points, as the core counts them
  const tagCount = hashtagCount(text);
  const captionOver = captionCount > INSTAGRAM_MAX_CAPTION;
  const tagsOver = tagCount > INSTAGRAM_MAX_HASHTAGS;
  const instagramReady = !toInstagram || (!captionOver && !tagsOver);
  const tiktokCount = text.length; // UTF-16 units, as TikTok and the core count them
  const tiktokOver = tiktokCount > TIKTOK_MAX_CAPTION;
  const canPublish =
    videoId !== '' && selected.length > 0 && !(toBluesky && over) && youtubeReady && instagramReady && !(toTiktok && tiktokOver) && !busy;
  const current = videos.find((v) => v.id === videoId);
  const shorts = current ? shortsNote(current) : null;
  const textLabel =
    toBluesky || targets.length === 0
      ? 'Post text (also the caption or description on other platforms)'
      : [toInstagram || toTiktok ? 'Caption' : null, toYoutube && (toInstagram || toTiktok ? 'description' : 'Description')]
          .filter(Boolean)
          .join(' and ');

  const publish = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      await api.publishNow({
        video_id: videoId,
        account_ids: selected,
        text,
        alt: alt.trim() || null,
        title: toYoutube ? title.trim() : null,
        privacy: toYoutube && privacy !== '' ? privacy : null,
        made_for_kids: toYoutube ? madeForKids : null,
      });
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
      <section aria-labelledby="targets-heading">
        <h2 id="targets-heading">Publish to</h2>
        {accounts !== null && accounts.length === 0 ? (
          <p className="hint">Connect an account on the Accounts page first.</p>
        ) : (
          (accounts ?? []).map((a) => (
            <label key={a.id} className="check">
              <input type="checkbox" checked={selected.includes(a.id)} onChange={() => toggle(a.id)} />
              {formatHandle(a.handle)} <span className="hint">{PLATFORM_SHORT[a.platform] ?? a.platform}</span>
            </label>
          ))
        )}
      </section>
      <section aria-labelledby="post-heading">
        <h2 id="post-heading">Post</h2>
        <label>
          {textLabel}
          <textarea value={text} onChange={(e) => setText(e.target.value)} rows={4} />
        </label>
        {hasBluesky && (
          <p className={over ? 'counter over' : 'counter'}>
            {count} / {BLUESKY_MAX_GRAPHEMES}
          </p>
        )}
        {toInstagram && (
          <>
            <p className={captionOver ? 'counter over' : 'counter'}>
              {captionCount} / {INSTAGRAM_MAX_CAPTION}
            </p>
            <p className={tagsOver ? 'counter over' : 'counter'}>
              {tagCount} / {INSTAGRAM_MAX_HASHTAGS} hashtags
            </p>
          </>
        )}
        <label>
          Alt text (describes the video for screen readers)
          <textarea value={alt} onChange={(e) => setAlt(e.target.value)} rows={2} />
        </label>
      </section>
      {toYoutube && (
        <section aria-labelledby="youtube-heading">
          <h2 id="youtube-heading">YouTube</h2>
          {shorts && <p className="hint">{shorts}</p>}
          <label>
            Title
            <input value={title} onChange={(e) => setTitle(e.target.value)} />
          </label>
          <p className={titleOver ? 'counter over' : 'counter'}>
            {titleCount} / {YOUTUBE_MAX_TITLE}
          </p>
          <label>
            Who can see it
            <select value={privacy} onChange={(e) => setPrivacy(e.target.value as Privacy | '')}>
              <option value="">Choose…</option>
              {PRIVACY_OPTIONS.map((p) => (
                <option key={p} value={p}>
                  {PRIVACY_LABEL[p]}
                </option>
              ))}
            </select>
          </label>
          <fieldset className="radio-group">
            <legend>Audience (required by YouTube and COPPA)</legend>
            <label className="check">
              <input
                type="radio"
                name="made-for-kids"
                checked={madeForKids === true}
                onChange={() => setMadeForKids(true)}
              />
              Yes, it&apos;s made for kids
            </label>
            <label className="check">
              <input
                type="radio"
                name="made-for-kids"
                checked={madeForKids === false}
                onChange={() => setMadeForKids(false)}
              />
              No, it&apos;s not made for kids
            </label>
          </fieldset>
        </section>
      )}
      {toTiktok && (
        <section aria-labelledby="tiktok-heading">
          <h2 id="tiktok-heading">TikTok</h2>
          <p className="hint">
            TikTok gets the video as a draft in your TikTok app. Open TikTok on your phone, paste the caption (Fanout
            copies it from the Dashboard), and post.
          </p>
          <p className={tiktokOver ? 'counter over' : 'counter'}>
            {tiktokCount} / {TIKTOK_MAX_CAPTION}
          </p>
        </section>
      )}
      {toInstagram && (
        <section aria-labelledby="instagram-heading">
          <h2 id="instagram-heading">Instagram</h2>
          <p className="hint">
            You post this one yourself: after Publish now, click Post on Instagram on the Dashboard. Fanout copies the
            caption and shows you the video file.
          </p>
        </section>
      )}
      <div>
        <button type="submit" className="primary" disabled={!canPublish}>
          Publish now
        </button>
      </div>
    </form>
  );
}
