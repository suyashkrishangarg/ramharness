import { useEffect, useMemo, useState } from 'react';
import { keys } from '../lib/platform';
import { type ChatMatch, useStore } from '../lib/store';
import { useDismiss } from './common';
import { pickProject } from './chat-actions';
import * as Icon from './icons';

interface Entry {
  key: string;
  label: string;
  hint?: string;
  /** The words found in a chat. */
  said?: string;
  icon: typeof Icon.Plus;
  run: () => void;
}

export function Palette() {
  const s = useStore();
  const [q, setQ] = useState('');
  const [sel, setSel] = useState(0);
  const ref = useDismiss<HTMLDivElement>(s.paletteOpen, () => s.setPalette(false));

  const [found, setFound] = useState<ChatMatch[]>([]);
  useEffect(() => {
    setFound([]);
    if (q.trim().length < 3) return;
    let live = true;
    const wait = setTimeout(() => {
      s.searchChats(q.trim()).then((m) => live && setFound(m), () => undefined);
    }, 250);
    return () => {
      live = false;
      clearTimeout(wait);
    };
  }, [q]);

  const entries = useMemo<Entry[]>(() => {
    const close = (fn: () => void) => () => {
      s.setPalette(false);
      fn();
    };
    const actions: Entry[] = [
      { key: 'new', label: 'New chat', hint: keys('Ctrl N'), icon: Icon.Plus, run: close(() => s.newChat()) },
      { key: 'open', label: 'Open project folder…', hint: keys('Ctrl O'), icon: Icon.Folder, run: close(() => void pickProject()) },
      { key: 'settings', label: 'Settings', hint: keys('Ctrl ,'), icon: Icon.Gear, run: close(() => s.openSettings('general')) },
      { key: 'models', label: 'Models', icon: Icon.Cpu, run: close(() => s.openSettings('models')) },
      { key: 'usage', label: 'Usage', icon: Icon.Chart, run: close(() => s.openSettings('usage')) },
      { key: 'keys', label: 'Providers and keys', icon: Icon.Key, run: close(() => s.openSettings('keys')) },
      { key: 'connectors', label: 'Connectors (MCP)', icon: Icon.Plug, run: close(() => s.openSettings('connectors')) },
      { key: 'theme', label: 'Toggle light / dark', icon: Icon.Moon, run: close(() => s.toggleTheme()) },
      { key: 'side', label: 'Toggle sidebar', hint: keys('Ctrl B'), icon: Icon.Sidebar, run: close(() => s.toggleSidebar()) },
      { key: 'library', label: 'Library', icon: Icon.Library, run: close(() => s.setView('library')) },
      { key: 'scheduled', label: 'Scheduled tasks', icon: Icon.Clock, run: close(() => s.setView('scheduled')) },
      { key: 'files', label: 'Show files', icon: Icon.Folder, run: close(() => s.setRight('files')) },
      { key: 'changes', label: 'Show changes', icon: Icon.Pencil, run: close(() => s.setRight('changes')) },
    ];
    const projects: Entry[] = s.projects.map((p) => ({
      key: 'p:' + p.path,
      label: `Switch to ${p.name}`,
      hint: p.path,
      icon: Icon.Folder,
      run: close(() => s.selectProject(p.path)),
    }));
    const chats: Entry[] = s.sessions
      .filter((r) => s.meta[r.session_id]?.title)
      .map((r) => ({
        key: r.session_id,
        label: s.meta[r.session_id]!.title!,
        hint: s.projectAt(s.meta[r.session_id]?.project)?.name,
        icon: Icon.Comment,
        run: close(() => void s.openSession(r.session_id)),
      }));
    const all = [...actions, ...projects, ...chats];
    if (!q) return [...chats.slice(0, 8), ...actions];
    const n = q.toLowerCase();
    const named = all.filter((e) => e.label.toLowerCase().includes(n) || e.hint?.toLowerCase().includes(n)).slice(0, 40);
    const said: Entry[] = found
      .filter((m) => !named.some((e) => e.key === m.session_id))
      .map((m) => ({
        key: m.session_id,
        label: s.titleFor(m.session_id) || 'Untitled',
        said: `${m.who === 'you' ? 'You' : 'Agent'}: ${m.text}`,
        icon: Icon.Comment,
        run: close(() => void s.openSession(m.session_id)),
      }));
    return [...named, ...said];
  }, [q, found, s.version]);

  if (!s.paletteOpen) return null;
  const pick = (i: number) => entries[i]?.run();
  return (
    <div className="overlay">
      <div className="modal palette" ref={ref} role="dialog" aria-label="Search">
        <input
          autoFocus
          placeholder="Search chats, what was said in them, and actions"
          value={q}
          onChange={(e) => {
            setQ(e.target.value);
            setSel(0);
          }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown') { e.preventDefault(); setSel(Math.min(sel + 1, entries.length - 1)); }
            if (e.key === 'ArrowUp') { e.preventDefault(); setSel(Math.max(sel - 1, 0)); }
            if (e.key === 'Enter') { e.preventDefault(); pick(sel); }
          }}
        />
        <div className="list">
          {entries.length === 0 && <div className="empty-note">Nothing matches.</div>}
          {entries.map((e, i) => (
            <button key={e.key} className={`opt ${i === sel ? 'sel' : ''}`} onMouseEnter={() => setSel(i)} onClick={() => pick(i)}>
              <e.icon size={15} />
              <span className="main"><span>{e.label}</span>{e.said && <span className="d">{e.said}</span>}</span>
              {e.hint && <span className="d">{e.hint}</span>}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}

export function Toasts() {
  const s = useStore();
  return (
    <div className="toasts" aria-live="polite">
      {s.toasts.map((t) => (
        <div key={t.id} className={`toast ${t.tone}`}>{t.text}</div>
      ))}
    </div>
  );
}
