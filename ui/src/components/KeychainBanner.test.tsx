import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { KeychainBanner } from './KeychainBanner';

describe('KeychainBanner', () => {
  it('renders nothing when the keychain works', () => {
    const { container } = render(<KeychainBanner status={{ available: true, message: null }} />);
    expect(container).toBeEmptyDOMElement();
  });

  it('explains the fail-closed state and shows the reason', () => {
    render(<KeychainBanner status={{ available: false, message: 'Secret Service not running' }} />);
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent(/cannot store sign-ins or client secrets/i);
    expect(alert).toHaveTextContent('Secret Service not running');
    expect(alert).toHaveTextContent(/GNOME Keyring or KWallet/);
  });
});
