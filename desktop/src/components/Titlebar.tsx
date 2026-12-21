// The window's own top edge: drag it, double-click it, close it. It replaces the system title
// bar, so the app is one sheet of paper to its edges.

import { getCurrentWindow } from '@tauri-apps/api/window';
import { useStore } from '../lib/store';
import * as Icon from './icons';

const MAC = navigator.userAgent.includes('Mac');

export function Titlebar() {
  const s = useStore();
  const win = () => getCurrentWindow();
  const controls = (
    <div className="win-controls">
      <button title="Minimize" onClick={() => void win().minimize()}><svg viewBox="0 0 10 10"><path d="M0 5.5h10" /></svg></button>
      <button title="Maximize or restore" onClick={() => void win().toggleMaximize()}><svg viewBox="0 0 10 10"><path d="M.5.5h9v9h-9z" /></svg></button>
      <button className="close" title="Close" onClick={() => void win().close()}><svg viewBox="0 0 10 10"><path d="m0 0 10 10M10 0 0 10" /></svg></button>
    </div>
  );
  return (
    <header className={`titlebar ${MAC ? 'mac' : ''}`} data-tauri-drag-region>
      {MAC && controls}
      <button className="icon-btn sm" title={`${s.sidebar ? 'Hide' : 'Show'} sidebar (Ctrl+B)`} onClick={() => s.toggleSidebar()}>
        <Icon.Sidebar size={15} />
      </button>
      <button className="icon-btn sm" title="Search chats and actions (Ctrl+K)" onClick={() => s.setPalette(true)}>
        <Icon.Search size={15} />
      </button>
      <span className="grab" data-tauri-drag-region />
      {!MAC && controls}
    </header>
  );
}
