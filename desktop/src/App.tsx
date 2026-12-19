import { useEffect } from 'react';
import { ChatView } from './components/ChatView';
import { Palette, Toasts } from './components/Palette';
import { RightPanel } from './components/RightPanel';
import { Sidebar, pickProject } from './components/Sidebar';
import { useStore } from './lib/store';
import { Settings } from './settings/Settings';

function useTheme(theme: string) {
  useEffect(() => {
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const apply = () => {
      const dark = theme === 'dark' || (theme === 'system' && mq.matches);
      document.documentElement.dataset.theme = dark ? 'dark' : 'light';
    };
    apply();
    mq.addEventListener('change', apply);
    return () => mq.removeEventListener('change', apply);
  }, [theme]);
}

export function App() {
  const s = useStore();
  useTheme(s.settings.theme);
  useEffect(() => {
    document.documentElement.style.setProperty('--fs', `${s.settings.fontSize}px`);
    document.documentElement.classList.toggle('reduce-motion', s.settings.reduceMotion);
  }, [s.settings.fontSize, s.settings.reduceMotion]);

  useEffect(() => {
    void s.init();
    const onKey = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      if (!mod) return;
      const k = e.key.toLowerCase();
      if (k === 'n' && !e.shiftKey) { e.preventDefault(); s.newChat(); }
      else if (k === 'k') { e.preventDefault(); s.setPalette(!s.paletteOpen); }
      else if (k === ',') { e.preventDefault(); s.openSettings(s.settingsPage ? null : 'general'); }
      else if (k === 'b') { e.preventDefault(); s.toggleSidebar(); }
      else if (k === 'o') { e.preventDefault(); void pickProject(); }
      else if (k === 'e' && e.shiftKey) { e.preventDefault(); s.setRight('changes'); }
      else if (k === 'f' && e.shiftKey) { e.preventDefault(); s.setRight('files'); }
    };
    window.addEventListener('keydown', onKey);
    // Keep links and the context menu native-feeling: no browser reload keys.
    const noReload = (e: KeyboardEvent) => { if (e.key === 'F5' || (e.ctrlKey && e.key.toLowerCase() === 'r')) e.preventDefault(); };
    window.addEventListener('keydown', noReload);
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('keydown', noReload);
    };
  }, []);

  if (!s.ready) return <div className="app" />;
  return (
    <div className="app">
      <Sidebar />
      <main className="main">
        <div className="split">
          <ChatView />
          <RightPanel />
        </div>
      </main>
      <Settings />
      <Palette />
      <Toasts />
    </div>
  );
}
