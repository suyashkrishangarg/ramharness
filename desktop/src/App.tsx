import { useEffect } from 'react';
import { ChatView } from './components/ChatView';
import { Guard } from './components/Guard';
import { Palette, Toasts } from './components/Palette';
import { RightPanel } from './components/RightPanel';
import { Topbar, WindowButtons } from './components/Chrome';
import { pickProject } from './components/chat-actions';
import { Sidebar } from './components/Sidebar';
import { isMod, MAC } from './lib/platform';
import { type ShortcutId, actionFor, pressed } from './lib/shortcuts';
import { type Store, useStore } from './lib/store';
import { Library } from './components/Artifacts';
import { Scheduled } from './components/Scheduled';
import { Addons } from './settings/Addons';
import { Settings } from './settings/Settings';

const RUN: Record<ShortcutId, (s: Store) => void> = {
  new: (s) => s.newChat(),
  temporary: (s) => s.newChat(true),
  search: (s) => s.setPalette(!s.paletteOpen),
  settings: (s) => s.openSettings(s.settingsPage ? null : 'general'),
  sidebar: (s) => s.toggleSidebar(),
  open: () => void pickProject(),
  panel: (s) => s.togglePanel(),
  terminal: (s) => s.setRight('terminal'),
  side: (s) => s.setRight('side'),
  changes: (s) => s.setRight('changes'),
  files: (s) => s.setRight('files'),
  find: (s) => { if (s.view === 'chat') s.setFind(true); },
};

export function App() {
  const s = useStore();
  useEffect(() => {
    document.documentElement.style.setProperty('--fs', `${s.settings.fontSize}px`);
    const font = s.settings.codeFont.replace(/[^\p{L}\p{N} ._-]/gu, '').trim();
    if (font) document.documentElement.style.setProperty('--code-font', `'${font}'`);
    else document.documentElement.style.removeProperty('--code-font');
    document.documentElement.dataset.code = s.settings.codeTheme;
    document.documentElement.classList.toggle('reduce-motion', s.settings.reduceMotion);
  }, [s.settings.fontSize, s.settings.codeFont, s.settings.codeTheme, s.settings.reduceMotion]);

  useEffect(() => {
    void s.init();
    const onKey = (e: KeyboardEvent) => {
      // On a Mac, Option with an arrow moves by a word; back and forward are ⌘[ and ⌘].
      const [back, on] = MAC ? ['[', ']'] : ['ArrowLeft', 'ArrowRight'];
      if ((MAC ? e.metaKey : e.altKey) && (e.key === back || e.key === on)) { e.preventDefault(); s.go(e.key === back ? -1 : 1); return; }
      if (isMod(e)) {
        const step = { '=': 0.1, '+': 0.1, '-': -0.1 }[e.key];
        if (step || e.key === '0') { e.preventDefault(); s.setZoom(step ? s.zoom + step : 1); return; }
      }
      const id = actionFor(pressed(e) ?? '', s.settings.shortcuts);
      if (!id) return;
      e.preventDefault();
      RUN[id](s);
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
          <Guard on=""><Sidebar /></Guard>
          <main className={`main ${s.view === 'chat' && s.rightPanel ? 'with-panel' : ''}`}>
            {s.view === 'chat' ? (
              <>
                <Guard on={s.activeChat}><ChatView /></Guard>
                <Guard on={`${s.activeChat} ${s.rightPanel}`}><RightPanel /></Guard>
              </>
            ) : (
              <div className="chat">
                <Topbar />
                <Guard on={s.view}>{s.view === 'library' ? <Library /> : s.view === 'plugins' ? <Addons /> : <Scheduled />}</Guard>
              </div>
            )}
          </main>
        </>
      )}
      <WindowButtons />
      <Guard on={`settings ${s.settingsPage}`}><Settings /></Guard>
      <Palette />
      <Toasts />
    </div>
  );
}
