import { useEffect, useState } from 'react';
import { CredentialsPanel } from '../components/CredentialsPanel';
import { KeychainBanner } from '../components/KeychainBanner';
import { SettingsForm } from '../components/SettingsForm';
import { errorMessage } from '../lib/errors';
import { api, type AppSettings, type ClientCredential, type CredentialInput, type KeychainStatus, type PlatformInfo } from '../lib/ipc';

interface Loaded {
  keychain: KeychainStatus;
  catalog: PlatformInfo[];
  settings: AppSettings;
}

export function SettingsPage() {
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [credentials, setCredentials] = useState<ClientCredential[]>([]);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    Promise.all([api.keychainStatus(), api.platformCatalog(), api.getSettings(), api.listCredentials()])
      .then(([keychain, catalog, settings, creds]) => {
        if (cancelled) return;
        setLoaded({ keychain, catalog, settings });
        setCredentials(creds);
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(errorMessage(e));
      });
    return () => {
      cancelled = true;
    };
  }, []);

  if (error) {
    return (
      <p role="alert" className="error">
        {error}
      </p>
    );
  }
  if (!loaded) return <p className="hint">Loading settings…</p>;

  const create = async (input: CredentialInput) => {
    const created = await api.createCredential(input);
    setCredentials((prev) => [...prev, created]);
  };
  const remove = async (id: string) => {
    await api.deleteCredential(id);
    setCredentials((prev) => prev.filter((c) => c.id !== id));
  };

  return (
    <div className="stack">
      <KeychainBanner status={loaded.keychain} />
      <section aria-labelledby="general-heading">
        <h2 id="general-heading">General</h2>
        <SettingsForm initial={loaded.settings} onSave={api.saveSettings} />
      </section>
      <section aria-labelledby="credentials-heading">
        <h2 id="credentials-heading">Developer credentials</h2>
        <p className="hint">
          Fanout uses your own developer apps, so no shared secret ships with it. Bluesky needs no credentials. X has
          no free API and is supported in manual mode only.
        </p>
        <CredentialsPanel
          catalog={loaded.catalog}
          credentials={credentials}
          keychainAvailable={loaded.keychain.available}
          onCreate={create}
          onDelete={remove}
        />
      </section>
    </div>
  );
}
