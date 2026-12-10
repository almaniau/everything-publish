import { render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

vi.mock('./routes/SettingsPage', () => ({ SettingsPage: () => <p>settings page</p> }));
const { App } = await import('./App');

describe('App', () => {
  it('renders the shell with the settings page', () => {
    render(<App />);
    expect(screen.getByRole('heading', { level: 1, name: 'Fanout' })).toBeInTheDocument();
    expect(screen.getByRole('navigation', { name: 'Main' })).toHaveTextContent('Settings');
    expect(screen.getByText('settings page')).toBeInTheDocument();
  });
});
