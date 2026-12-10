import { useEffect, useState, type FormEvent } from 'react';
import { KeychainBanner } from '../components/KeychainBanner';
import { errorMessage } from '../lib/errors';
import { api, IpcError, type ConnectedAccount, type KeychainStatus } from '../lib/ipc';

export function AccountsPage() {
  const [accounts, setAccounts] = useState<ConnectedAccount[]>([]);
  const [keychain, setKeychain] = useState<KeychainStatus | null>(null);
  const [handle, setHandle] = useState('');
  const [connecting, setConnecting] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    Promise.all([api.keychainStatus(), api.listAccounts()])
      .then(([k, list]) => {
        if (cancelled) return;
        setKeychain(k);
        setAccounts(list);
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(errorMessage(e));
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const connect = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    setNotice(null);
    setConnecting(true);
    try {
      const account = await api.connectBluesky(handle.trim());
      setAccounts((prev) => [...prev.filter((a) => a.id !== account.id), account]);
      setHandle('');
    } catch (err) {
      if (err instanceof IpcError && err.code === 'canceled') setNotice(err.message);
      else setError(errorMessage(err));
    } finally {
      setConnecting(false);
    }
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

  const canConnect = keychain?.available === true && handle.trim() !== '' && !connecting;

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
                  <strong>@{a.handle}</strong> <span className="hint">Bluesky</span>
                  {a.status === 'needs_reauth' && <span className="badge badge-warn">Reconnect needed</span>}
                </span>
                <button type="button" aria-label={`Disconnect @${a.handle}`} onClick={() => void disconnect(a.id)}>
                  Disconnect
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>
      <section aria-labelledby="connect-heading">
        <h2 id="connect-heading">Connect Bluesky</h2>
        <form onSubmit={(e) => void connect(e)} className="inline-form">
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
          <button type="submit" disabled={!canConnect}>
            Connect
          </button>
          {connecting && (
            <button type="button" onClick={() => void api.cancelConnect()}>
              Cancel
            </button>
          )}
        </form>
        {connecting && <p className="hint">Finish signing in in your browser, then come back here.</p>}
        {notice && <p className="hint">{notice}</p>}
      </section>
    </div>
  );
}
