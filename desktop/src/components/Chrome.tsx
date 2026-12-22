// The window's edges. There is no system title bar: the top strip of the sidebar and of each
// page is what you drag, and the window buttons sit over the right end of it. A Mac draws its
// own buttons over the left end (tauri.macos.conf.json).

import { type ReactNode } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { keys, MAC } from '../lib/platform';
import { useStore } from '../lib/store';
import * as Icon from './icons';

document.documentElement.classList.toggle('mac', MAC);

export function WindowButtons() {
  if (MAC) return null;
  const win = () => getCurrentWindow();
  return (
    <div className="win-controls">
      <button title="Minimize" onClick={() => void win().minimize()}><svg viewBox="0 0 10 10"><path d="M0 5.5h10" /></svg></button>
      <button title="Maximize or restore" onClick={() => void win().toggleMaximize()}><svg viewBox="0 0 10 10"><path d="M.5.5h9v9h-9z" /></svg></button>
      <button className="close" title="Close" onClick={() => void win().close()}><svg viewBox="0 0 10 10"><path d="m0 0 10 10M10 0 0 10" /></svg></button>
    </div>
  );
}

/** Sidebar, back and forward: in the sidebar while it is open, else at the start of the page. */
export function Nav() {
  const s = useStore();
  return (
    <div className="nav">
      <button className="icon-btn" title={s.tip(`${s.sidebar ? 'Hide' : 'Show'} sidebar`, 'sidebar')} onClick={() => s.toggleSidebar()}>
        <Icon.Sidebar size={17} />
      </button>
      <button className="icon-btn" title={keys('Back (Alt+Left)')} disabled={!s.canGo(-1)} onClick={() => s.go(-1)}>
        <Icon.Chevron size={17} style={{ transform: 'rotate(180deg)' }} />
      </button>
      <button className="icon-btn" title={keys('Forward (Alt+Right)')} disabled={!s.canGo(1)} onClick={() => s.go(1)}>
        <Icon.Chevron size={17} />
      </button>
      {!s.sidebar && (
        <button className="icon-btn" title={s.tip('New chat', 'new')} onClick={() => s.newChat()}>
          <Icon.Plus size={17} />
        </button>
      )}
    </div>
  );
}

export function Topbar({ children }: { children?: ReactNode }) {
  const s = useStore();
  return (
    <header className="topbar" data-tauri-drag-region>
      {!s.sidebar && <Nav />}
      {children}
    </header>
  );
}
