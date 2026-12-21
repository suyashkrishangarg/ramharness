import { useEffect } from 'react';
import { ChatView } from './components/ChatView';
import { Palette, Toasts } from './components/Palette';
import { RightPanel } from './components/RightPanel';
import { Sidebar, pickProject } from './components/Sidebar';
import { useStore } from './lib/store';
import { Library } from './components/Artifacts';
import { Scheduled } from './components/Scheduled';
import { Titlebar } from './components/Titlebar';
import { Settings } from './settings/Settings';

export function App() {
  const s = useStore();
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

  return (
    <div className="window">
      <Titlebar />
      {s.ready && (
        <div className="app">
          <Sidebar />
          <main className="main">
            {s.view === 'library' && <Library />}
            {s.view === 'scheduled' && <Scheduled />}
            {s.view === 'chat' && (
              <div className="split">
                <ChatView />
                <RightPanel />
              </div>
            )}
          </main>
        </div>
      )}
      <Settings />
      <Palette />
      <Toasts />
    </div>
  );
}
