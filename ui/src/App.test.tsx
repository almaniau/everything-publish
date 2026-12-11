import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';

vi.mock('./routes/SettingsPage', () => ({ SettingsPage: () => <p>settings page</p> }));
vi.mock('./routes/AccountsPage', () => ({
  AccountsPage: ({ onOpenSettings }: { onOpenSettings: () => void }) => (
    <button type="button" onClick={onOpenSettings}>
      accounts page
    </button>
  ),
}));
vi.mock('./routes/DashboardPage', () => ({ DashboardPage: () => <p>dashboard page</p> }));
vi.mock('./routes/ComposePage', () => ({
  ComposePage: ({ onPublished }: { onPublished: () => void }) => (
    <button type="button" onClick={onPublished}>
      fake publish
    </button>
  ),
}));
const { App } = await import('./App');

describe('App', () => {
  it('starts on Compose and navigates between pages', async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(screen.getByRole('heading', { level: 1, name: 'Fanout' })).toBeInTheDocument();
    const nav = screen.getByRole('navigation', { name: 'Main' });
    expect(screen.getByRole('button', { name: 'Compose' })).toHaveAttribute('aria-current', 'page');
    for (const [label, text] of [
      ['Dashboard', 'dashboard page'],
      ['Accounts', 'accounts page'],
      ['Settings', 'settings page'],
    ] as const) {
      await user.click(screen.getByRole('button', { name: label }));
      expect(screen.getByText(text)).toBeInTheDocument();
      expect(nav.querySelector('[aria-current="page"]')).toHaveTextContent(label);
    }
  });

  it('moves to the dashboard after publishing', async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(screen.getByRole('button', { name: 'fake publish' }));
    expect(screen.getByText('dashboard page')).toBeInTheDocument();
  });

  it('opens Settings from the Accounts page', async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(screen.getByRole('button', { name: 'Accounts' }));
    await user.click(screen.getByRole('button', { name: 'accounts page' }));
    expect(screen.getByText('settings page')).toBeInTheDocument();
  });
});
