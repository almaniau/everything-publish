import { useEffect, useState, type FormEvent } from 'react';
import { KeychainBanner } from '../components/KeychainBanner';
import { errorMessage } from '../lib/errors';
import {
  api,
  IpcError,
  PUBLISHABLE,
  type ClientCredential,
  type ConnectedAccount,
  type KeychainStatus,
  type PlatformInfo,
} from '../lib/ipc';
import { accountName, metaRedirect } from '../lib/text';

export function AccountsPage({ onOpenSettings }: { onOpenSettings: () => void }) {
  const [accounts, setAccounts] = useState<ConnectedAccount[]>([]);
  const [catalog, setCatalog] = useState<PlatformInfo[]>([]);
  const [credentials, setCredentials] = useState<ClientCredential[]>([]);
  const [keychain, setKeychain] = useState<KeychainStatus | null>(null);
  const [handle, setHandle] = useState('');
  const [connecting, setConnecting] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    Promise.all([api.keychainStatus(), api.listAccounts(), api.platformCatalog(), api.listCredentials()])
      .then(([k, list, cat, creds]) => {
        if (cancelled) return;
        setKeychain(k);
        setAccounts(list);
        setCatalog(cat);
        setCredentials(creds);
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(errorMessage(e));
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const label = (id: ConnectedAccount['platform']) => catalog.find((p) => p.id === id)?.label ?? id;

  const run = async (start: () => Promise<ConnectedAccount | ConnectedAccount[]>) => {
    setError(null);
    setNotice(null);
    setConnecting(true);
    try {
      const result = await start();
      const added = Array.isArray(result) ? result : [result];
      const ids = new Set(added.map((a) => a.id));
      setAccounts((prev) => [...prev.filter((a) => !ids.has(a.id)), ...added]);
      return true;
    } catch (err) {
      if (err instanceof IpcError && err.code === 'canceled') setNotice(err.message);
      else setError(errorMessage(err));
      return false;
    } finally {
      setConnecting(false);
    }
  };

  const connectBluesky = async (e: FormEvent) => {
    e.preventDefault();
    if (await run(() => api.connectBluesky(handle.trim()))) setHandle('');
  };

  const disconnect = async (id: string) => {
    setError(null);
    try {
      await api.disconnectAccount(id);
      setAccounts((prev) => prev.filter((a) => a.id !== id));
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  const keychainOk = keychain?.available === true;
  const canConnectBluesky = keychainOk && handle.trim() !== '' && !connecting;
  const youtubeClient = credentials.find((c) => c.platform === 'youtube' && c.has_secret);
  const metaApp = credentials.find((c) => c.platform === 'facebook_page');
  const metaClient = metaApp?.has_secret ? metaApp : undefined;

  const body = (p: PlatformInfo) => {
    if (p.id === 'bluesky')
      return (
        <form onSubmit={(e) => void connectBluesky(e)} className="inline-form">
          <label>
            Bluesky handle
            <input
              value={handle}
              onChange={(e) => setHandle(e.target.value)}
              placeholder="you.bsky.social"
              autoComplete="off"
              spellCheck={false}
              disabled={connecting}
            />
          </label>
          <button type="submit" disabled={!canConnectBluesky}>
            Connect
          </button>
        </form>
      );
    if (p.id === 'youtube')
      return youtubeClient ? (
        <button
          type="button"
          disabled={!keychainOk || connecting}
          onClick={() => void run(() => api.connectYoutube(youtubeClient.id))}
        >
          Connect YouTube
        </button>
      ) : (
        <p className="hint">
          Add your Google OAuth client (client ID and secret) in Settings first. The setup guide walks you through it.{' '}
          <button type="button" onClick={onOpenSettings}>
            Open Settings
          </button>
        </p>
      );
    if (p.id === 'facebook_page')
      return metaClient ? (
        <>
          <p className="hint">
            One Meta sign-in connects every Facebook Page you grant, plus the Instagram account linked to each.
          </p>
          <button
            type="button"
            disabled={!keychainOk || connecting}
            onClick={() => void run(() => api.connectMeta(metaClient.id))}
          >
            Connect Meta
          </button>
        </>
      ) : (
        <p className="hint">
          Add your Meta app (App ID and secret) in Settings first, and register{' '}
          <code>{metaRedirect(metaApp?.redirect_port ?? undefined)}</code> as its redirect URL. The setup guide walks
          you through it.{' '}
          <button type="button" onClick={onOpenSettings}>
            Open Settings
          </button>
        </p>
      );
    if (p.id === 'instagram')
      return (
        <p className="hint">
          Instagram connects through the Facebook Page it is linked to: use Connect Meta on the Facebook Page card. It
          needs an Instagram Business or Creator account.
        </p>
      );
    if (p.verdict === 'manual_only')
      return <p className="hint">Assisted manual posting is planned: Fanout will prepare the post for you.</p>;
    return <p className="hint">Coming soon.</p>;
  };

  return (
    <div className="stack">
      {keychain && <KeychainBanner status={keychain} />}
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      <section aria-labelledby="accounts-heading">
        <h2 id="accounts-heading">Connected accounts</h2>
        {accounts.length === 0 ? (
          <p className="hint">No accounts connected yet.</p>
        ) : (
          <ul className="list">
            {accounts.map((a) => (
              <li key={a.id} className="row">
                <span>
                  <strong>{accountName(a)}</strong> <span className="hint">{label(a.platform)}</span>
                  {a.display_name && a.display_name !== a.handle && <span className="hint"> · {a.display_name}</span>}
                  {a.status === 'needs_reauth' && <span className="badge badge-warn">Reconnect needed</span>}
                </span>
                <button
                  type="button"
                  aria-label={`Disconnect ${accountName(a)}`}
                  onClick={() => void disconnect(a.id)}
                >
                  Disconnect
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>
      <section aria-labelledby="connect-heading" className="stack">
        <h2 id="connect-heading">Add an account</h2>
        {connecting && (
          <div className="actions">
            <p className="hint">Finish signing in in your browser, then come back here.</p>
            <button type="button" onClick={() => void api.cancelConnect()}>
              Cancel
            </button>
          </div>
        )}
        {notice && <p className="hint">{notice}</p>}
        {[...catalog]
          .sort((a, b) => Number(PUBLISHABLE.includes(b.id)) - Number(PUBLISHABLE.includes(a.id)))
          .map((p) => (
            <article key={p.id} className="platform-card" aria-labelledby={`platform-${p.id}`}>
              <h3 id={`platform-${p.id}`}>{p.label}</h3>
              {body(p)}
            </article>
          ))}
      </section>
    </div>
  );
}
