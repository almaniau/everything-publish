import type { KeychainStatus } from '../lib/ipc';

export function KeychainBanner({ status }: { status: KeychainStatus }) {
  if (status.available) return null;
  return (
    <div role="alert" className="banner banner-error">
      <p>
        <strong>Your OS keychain is unavailable.</strong> Fanout cannot store sign-ins or client secrets until it
        works, and it will never fall back to saving them in a file.
      </p>
      {status.message && <p className="banner-detail">Reason: {status.message}</p>}
      <p>
        On Linux, install and start GNOME Keyring or KWallet, then restart Fanout. On macOS and Windows, make sure you
        are signed in to your normal user account.
      </p>
    </div>
  );
}
