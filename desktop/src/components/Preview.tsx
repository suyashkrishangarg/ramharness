// A local server's page beside the chat, so a change can be seen as it is made.

import { useEffect, useState } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { type Chat, useStore } from '../lib/store';
import { localUrls } from '../lib/preview';
import * as Icon from './icons';

export function Preview({ chat }: { chat: Chat }) {
  const s = useStore();
  const found = localUrls(chat.transcript.items);
  const [typed, setTyped] = useState(chat.preview || found[0] || '');
  const [round, setRound] = useState(0);
  const url = chat.preview || found[0] || '';
  useEffect(() => setTyped(url), [url]);
  // The page is drawn again after each turn, when files may have changed.
  useEffect(() => {
    if (!chat.busy) setRound((n) => n + 1);
  }, [chat.busy]);
  const go = (to: string) => {
    const full = localUrls([], /^\d+$/.test(to) ? `http://localhost:${to}` : /^https?:/.test(to) ? to : `http://${to}`)[0];
    if (!full) {
      s.toast('Only pages on this computer show here, like localhost:3000. Others open in your browser.');
      return;
    }
    chat.preview = full;
    setRound((n) => n + 1);
    s.emit();
  };
  return (
    <div className="preview">
      <form className="file-bar" onSubmit={(e) => { e.preventDefault(); go(typed.trim()); }}>
        <input className="input" aria-label="Address" placeholder="localhost:3000" value={typed} onChange={(e) => setTyped(e.target.value)} />
        <button type="button" className="icon-btn sm" title="Reload" disabled={!url} onClick={() => setRound(round + 1)}><Icon.Retry size={14} /></button>
        <button type="button" className="icon-btn sm" title="Open in your browser" disabled={!url} onClick={() => void openUrl(url)}><Icon.External size={14} /></button>
      </form>
      {found.length > 1 && (
        <div className="preview-found">
          {found.map((u) => <button key={u} className={`btn sm ${u === url ? '' : 'ghost'}`} onClick={() => go(u)}>{u.replace(/^https?:\/\//, '')}</button>)}
        </div>
      )}
      {url ? (
        <iframe key={`${url}#${round}`} title="Preview" src={url} sandbox="allow-scripts allow-same-origin allow-forms allow-modals allow-popups allow-downloads" />
      ) : (
        <div className="empty-note">Start your project's server, here in the terminal or by asking the agent. Its page shows up once an address like localhost:3000 is printed.</div>
      )}
    </div>
  );
}
