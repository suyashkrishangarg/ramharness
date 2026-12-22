import { useEffect } from 'react';
import { ChatView } from './components/ChatView';
import { Palette, Toasts } from './components/Palette';
import { RightPanel } from './components/RightPanel';
import { Topbar, WindowButtons } from './components/Chrome';
import { pickProject } from './components/chat-actions';
import { Sidebar } from './components/Sidebar';
import { isMod, MAC } from './lib/platform';
import { useStore } from './lib/store';
import { Library } from './components/Artifacts';
import { Scheduled } from './components/Scheduled';
import { Addons } from './settings/Addons';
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
      // On a Mac, Option with an arrow moves by a word; back and forward are ⌘[ and ⌘].
      const [back, on] = MAC ? ['[', ']'] : ['ArrowLeft', 'ArrowRight'];
      if ((MAC ? e.metaKey : e.altKey) && (e.key === back || e.key === on)) { e.preventDefault(); s.go(e.key === back ? -1 : 1); return; }
      const mod = isMod(e);
      if (!mod) return;
      const k = e.key.toLowerCase();
      if (k === 'n' && !e.shiftKey) { e.preventDefault(); s.newChat(); }
      else if (k === 'k') { e.preventDefault(); s.setPalette(!s.paletteOpen); }
      else if (k === ',') { e.preventDefault(); s.openSettings(s.settingsPage ? null : 'general'); }
      else if (k === 'b') { e.preventDefault(); s.toggleSidebar(); }
      else if (k === 'o') { e.preventDefault(); void pickProject(); }
      else if (k === ';') { e.preventDefault(); s.setRight('side'); }
      else if (k === '`') { e.preventDefault(); s.setRight('terminal'); }
      else if (k === 'f' && !e.shiftKey) { e.preventDefault(); if (s.view === 'chat') s.setFind(true); }
      else if (k === '=' || k === '+') { e.preventDefault(); s.setZoom(s.zoom + 0.1); }
      else if (k === '-') { e.preventDefault(); s.setZoom(s.zoom - 0.1); }
      else if (k === '0') { e.preventDefault(); s.setZoom(1); }
      else if (k === 'i' && e.shiftKey) { e.preventDefault(); s.newChat(true); }
      else if (k === 'j') { e.preventDefault(); s.togglePanel(); }
      else if (k === 'e' && e.shiftKey) { e.preventDefault(); s.setRight('changes'); }
      else if (k === 'f' && e.shiftKey) { e.preventDefault(); s.setRight('files'); }
    };
    window.addEventListener('keydown', onKey);
    // Keep links and the context menu native-feeling: no browser reload keys.
    const noReload = (e: KeyboardEvent) => { if (e.key === 'F5' || (isMod(e) && e.key.toLowerCase() === 'r')) e.preventDefault(); };
    window.addEventListener('keydown', noReload);
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('keydown', noReload);
    };
  }, []);

  return (
    <div className="window">
      {s.ready && (
        <>
          <Sidebar />
          <main className={`main ${s.view === 'chat' && s.rightPanel ? 'with-panel' : ''}`}>
            {s.view === 'chat' ? (
              <>
                <ChatView />
                <RightPanel />
              </>
            ) : (
              <div className="chat">
                <Topbar />
                {s.view === 'library' ? <Library /> : s.view === 'plugins' ? <Addons /> : <Scheduled />}
              </div>
            )}
          </main>
        </>
      )}
      <WindowButtons />
      <Settings />
      <Palette />
      <Toasts />
    </div>
  );
}
