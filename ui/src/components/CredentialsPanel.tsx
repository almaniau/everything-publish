import { useState, type FormEvent } from 'react';
import type { ClientCredential, CredentialInput, PlatformId, PlatformInfo } from '../lib/ipc';
import { errorMessage } from '../lib/errors';
import { SIGNS_IN_THROUGH, credentialLabel } from '../lib/text';

export interface CredentialsPanelProps {
  catalog: PlatformInfo[];
  credentials: ClientCredential[];
  keychainAvailable: boolean;
  onCreate: (input: CredentialInput) => Promise<void>;
  onDelete: (id: string) => Promise<void>;
}

const DEFAULT_PORT = '53682';

const VERDICT_TEXT: Record<PlatformInfo['verdict'], string> = {
  full: 'Free',
  limited: 'Free with limits',
  manual_only: 'Manual only',
};

function redirectText(c: ClientCredential): string {
  if (c.redirect_mode === 'fixed') return `Port ${c.redirect_port ?? ''}`;
  if (c.redirect_mode === 'random') return 'Any free port';
  return 'None';
}

export function CredentialsPanel({ catalog, credentials, keychainAvailable, onCreate, onDelete }: CredentialsPanelProps) {
  const eligible = catalog.filter(
    (p) => (p.requires_client_id || p.requires_instance_url) && SIGNS_IN_THROUGH[p.id] === undefined,
  );
  const [platform, setPlatform] = useState<PlatformId | undefined>(eligible[0]?.id);
  const [clientId, setClientId] = useState('');
  const [secret, setSecret] = useState('');
  const [port, setPort] = useState(DEFAULT_PORT);
  const [instanceUrl, setInstanceUrl] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);

  const info = catalog.find((p) => p.id === platform);
  const labelOf = (id: PlatformId) => credentialLabel(id, catalog.find((p) => p.id === id)?.label ?? id);
  const isMeta = info?.id === 'facebook_page';

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!info) return;
    setBusy(true);
    setError(null);
    try {
      await onCreate({
        platform: info.id,
        client_id: clientId.trim(),
        client_secret: secret.trim() ? secret : null,
        redirect_port: info.redirect_mode === 'fixed' ? Number(port) : null,
        instance_url: info.requires_instance_url ? instanceUrl.trim() || null : null,
      });
      setClientId('');
      setSecret('');
      setInstanceUrl('');
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (id: string) => {
    setError(null);
    try {
      await onDelete(id);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setConfirming(null);
    }
  };

  return (
    <div className="stack">
      <form className="stack" onSubmit={submit} noValidate>
        <label className="field">
          <span>Platform</span>
          <select value={platform} onChange={(e) => setPlatform(e.target.value as PlatformId)}>
            {eligible.map((p) => (
              <option key={p.id} value={p.id}>
                {credentialLabel(p.id, p.label)}
              </option>
            ))}
          </select>
        </label>
        {info && (
          <div className="platform-card">
            <span className={`badge badge-${info.verdict}`}>{VERDICT_TEXT[info.verdict]}</span>
            <p>{info.summary}</p>
            <p className="hint">Facts checked on {info.verified_on}.</p>
          </div>
        )}
        <label className="field">
          <span>{isMeta ? 'App ID' : 'Client ID'}</span>
          <input
            type="text"
            value={clientId}
            onChange={(e) => setClientId(e.target.value)}
            autoComplete="off"
            spellCheck={false}
          />
        </label>
        <label className="field">
          <span>
            {isMeta ? 'App secret' : info?.requires_client_secret ? 'Client secret' : 'Client secret (optional)'}
          </span>
          <input
            type="password"
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
            autoComplete="off"
            spellCheck={false}
          />
        </label>
        {info?.redirect_mode === 'fixed' && (
          <>
            <label className="field">
              <span>Redirect port</span>
              <input type="number" min={1024} max={65535} value={port} onChange={(e) => setPort(e.target.value)} />
            </label>
            <p className="hint">
              Register this redirect URL in the developer console:{' '}
              <code>{`http://${isMeta ? 'localhost' : '127.0.0.1'}:${port}/callback`}</code>
            </p>
          </>
        )}
        {info?.redirect_mode === 'random' && (
          <p className="hint">
            Register <code>http://127.0.0.1</code> as a loopback redirect. Fanout picks a free port each time.
          </p>
        )}
        {info?.requires_instance_url && (
          <label className="field">
            <span>Server URL</span>
            <input
              type="url"
              placeholder="https://mastodon.social"
              value={instanceUrl}
              onChange={(e) => setInstanceUrl(e.target.value)}
            />
          </label>
        )}
        <p className="hint">The client secret goes straight to your OS keychain. Fanout never shows it again.</p>
        <div className="actions">
          <button type="submit" disabled={!keychainAvailable || busy}>
            Save credentials
          </button>
        </div>
      </form>

      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}

      {credentials.length === 0 ? (
        <p className="hint">No developer credentials saved yet.</p>
      ) : (
        <table>
          <caption>Saved credentials</caption>
          <thead>
            <tr>
              <th scope="col">Platform</th>
              <th scope="col">Client ID</th>
              <th scope="col">Secret</th>
              <th scope="col">Redirect</th>
              <th scope="col">Server</th>
              <th scope="col">
                <span className="visually-hidden">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {credentials.map((c) => (
              <tr key={c.id}>
                <td>{labelOf(c.platform)}</td>
                <td>
                  <code>{c.client_id}</code>
                </td>
                <td>{c.has_secret ? 'Stored in keychain' : 'No secret'}</td>
                <td>{redirectText(c)}</td>
                <td>{c.instance_url ?? ''}</td>
                <td>
                  {confirming === c.id ? (
                    <>
                      <button type="button" className="danger" onClick={() => void remove(c.id)}>
                        Confirm delete
                      </button>{' '}
                      <button type="button" onClick={() => setConfirming(null)}>
                        Cancel
                      </button>
                    </>
                  ) : (
                    <button type="button" onClick={() => setConfirming(c.id)}>
                      Delete
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
