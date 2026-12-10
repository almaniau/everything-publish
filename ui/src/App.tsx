import { SettingsPage } from './routes/SettingsPage';

export function App() {
  return (
    <div className="app">
      <header className="topbar">
        <h1>Fanout</h1>
        <nav aria-label="Main">
          <span aria-current="page">Settings</span>
        </nav>
      </header>
      <main>
        <SettingsPage />
      </main>
    </div>
  );
}
