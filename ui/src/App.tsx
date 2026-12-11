import { useState } from 'react';
import { AccountsPage } from './routes/AccountsPage';
import { ComposePage } from './routes/ComposePage';
import { DashboardPage } from './routes/DashboardPage';
import { SettingsPage } from './routes/SettingsPage';

const PAGES = ['Compose', 'Dashboard', 'Accounts', 'Settings'] as const;
type Page = (typeof PAGES)[number];

export function App() {
  const [page, setPage] = useState<Page>('Compose');
  return (
    <div className="app">
      <header className="topbar">
        <h1>Fanout</h1>
        <nav aria-label="Main">
          {PAGES.map((p) => (
            <button
              key={p}
              type="button"
              className="nav-link"
              aria-current={p === page ? 'page' : undefined}
              onClick={() => setPage(p)}
            >
              {p}
            </button>
          ))}
        </nav>
      </header>
      <main>
        {page === 'Compose' && <ComposePage onPublished={() => setPage('Dashboard')} />}
        {page === 'Dashboard' && <DashboardPage />}
        {page === 'Accounts' && <AccountsPage onOpenSettings={() => setPage('Settings')} />}
        {page === 'Settings' && <SettingsPage />}
      </main>
    </div>
  );
}
