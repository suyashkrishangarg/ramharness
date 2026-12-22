import { Fragment, useEffect, useMemo, useState } from 'react';
import { keys } from '../lib/platform';
import { type ChatMatch, useStore } from '../lib/store';
import { KIND_NAMES } from '../lib/artifacts';
import { describe } from '../lib/schedules';
import { KIND_ICONS } from './Artifacts';
import { useDismiss } from './common';
import { findSettings } from '../settings/find';
import { pickProject, shortPath } from './chat-actions';
import * as Icon from './icons';

interface Entry {
  key: string;
  group: 'Chats' | 'Said in chats' | 'Folders' | 'Library' | 'Scheduled' | 'Settings' | 'Go to';
  label: string;
  hint?: string;
  /** The words found in a chat. */
  said?: string;
  icon: typeof Icon.Plus;
  run: () => void;
}

/** What the row of kinds above the results keeps. */
const KINDS: { label: string; groups?: Entry['group'][] }[] = [
  { label: 'All' },
  { label: 'Chats', groups: ['Chats', 'Said in chats'] },
  { label: 'Folders', groups: ['Folders'] },
  { label: 'Library', groups: ['Library'] },
  { label: 'Scheduled', groups: ['Scheduled'] },
  { label: 'Settings', groups: ['Settings', 'Go to'] },
];

export function Palette() {
  const s = useStore();
  const [q, setQ] = useState('');
  const [sel, setSel] = useState(0);
  const [kind, setKind] = useState(0);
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

  useEffect(() => {
    if (s.paletteOpen) return;
    setQ('');
    setKind(0);
    setSel(0);
  }, [s.paletteOpen]);

  const everything = useMemo<Entry[]>(() => {
    const close = (fn: () => void) => () => {
      s.setPalette(false);
      fn();
    };
    const actions = ([
      { key: 'new', label: 'New chat', hint: keys('Ctrl N'), icon: Icon.Plus, run: close(() => s.newChat()) },
      { key: 'open', label: 'Open project folder…', hint: keys('Ctrl O'), icon: Icon.Folder, run: close(() => void pickProject()) },
      { key: 'settings', label: 'Settings', hint: keys('Ctrl ,'), icon: Icon.Gear, run: close(() => s.openSettings('general')) },
      { key: 'plugins', label: 'Plugins', icon: Icon.Plug, run: close(() => s.openSettings('plugins')) },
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
    ] as Omit<Entry, 'group'>[]).map((e): Entry => ({ ...e, group: 'Go to' }));
    const settings: Entry[] = findSettings(q).slice(0, 6).map((f) => ({
      key: `s:${f.page}${f.title}`, group: 'Settings', label: f.title, hint: f.where, icon: Icon.Gear, run: close(() => s.openSettings(f.page)),
    }));
    const projects: Entry[] = s.projects.map((p) => ({
      key: 'p:' + p.path,
      group: 'Folders',
      label: p.name,
      hint: shortPath(p.path),
      icon: Icon.Folder,
      run: close(() => s.selectProject(p.path)),
    }));
    const chats: Entry[] = s.sessions
      .filter((r) => s.meta[r.session_id]?.title)
      .map((r) => ({
        key: r.session_id,
        group: 'Chats',
        label: s.meta[r.session_id]!.title!,
        hint: s.projectAt(s.meta[r.session_id]?.project)?.name,
        icon: Icon.Comment,
        run: close(() => void s.openSession(r.session_id)),
      }));
    const library: Entry[] = s.library.map((e) => ({
      key: `a:${e.sessionId}/${e.id}`,
      group: 'Library',
      label: e.title,
      hint: KIND_NAMES[e.kind],
      icon: KIND_ICONS[e.kind],
      run: close(() => void s.openArtifact(e)),
    }));
    const scheduled: Entry[] = s.schedules.map((t) => ({
      key: `t:${t.id}`, group: 'Scheduled', label: t.name, hint: describe(t), icon: Icon.Clock, run: close(() => s.setView('scheduled')),
    }));
    // Before anything is typed, "All" shows a little of each; one kind shows more of itself.
    if (!q) return kind ? [...chats.slice(0, 40), ...projects, ...library.slice(0, 40), ...scheduled, ...actions] : [...chats.slice(0, 6), ...projects.slice(0, 4), ...actions];
    const n = q.toLowerCase();
    const has = (e: Entry) => e.label.toLowerCase().includes(n) || e.hint?.toLowerCase().includes(n);
    const named = chats.filter(has).slice(0, 20);
    const said: Entry[] = found
      .filter((m) => !named.some((e) => e.key === m.session_id))
      .map((m) => ({
        key: m.session_id,
        group: 'Said in chats',
        label: s.titleFor(m.session_id) || 'Untitled',
        said: `${m.who === 'you' ? 'You' : 'Agent'}: ${m.text}`,
        icon: Icon.Comment,
        run: close(() => void s.openSession(m.session_id)),
      }));
    return [...named, ...projects.filter(has), ...library.filter(has).slice(0, 12), ...scheduled.filter(has), ...actions.filter(has), ...settings, ...said];
  }, [q, kind, found, s.version]);
  const groups = KINDS[kind].groups;
  const entries = groups ? everything.filter((e) => groups.includes(e.group)) : everything;

  if (!s.paletteOpen) return null;
  const pick = (i: number) => entries[i]?.run();
  const choose = (i: number) => {
    setKind((i + KINDS.length) % KINDS.length);
    setSel(0);
  };
  return (
    <div className="overlay">
      <div className="modal palette" ref={ref} role="dialog" aria-label="Search">
        <input
          autoFocus
          role="combobox"
          aria-expanded
          aria-controls="palette-list"
          aria-activedescendant={entries.length ? `palette-${sel}` : undefined}
          aria-label="Search"
          placeholder="Search chats, folders and settings"
          value={q}
          onChange={(e) => {
            setQ(e.target.value);
            setSel(0);
          }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown') { e.preventDefault(); setSel(Math.min(sel + 1, entries.length - 1)); }
            if (e.key === 'ArrowUp') { e.preventDefault(); setSel(Math.max(sel - 1, 0)); }
            if (e.key === 'Enter') { e.preventDefault(); pick(sel); }
            if (e.key === 'Tab') { e.preventDefault(); choose(kind + (e.shiftKey ? -1 : 1)); }
          }}
        />
        <div className="kinds" role="tablist" aria-label="Kind">
          {KINDS.map((k, i) => (
            <button key={k.label} role="tab" tabIndex={-1} aria-selected={i === kind} className={i === kind ? 'on' : ''} onMouseDown={(e) => e.preventDefault()} onClick={() => choose(i)}>{k.label}</button>
          ))}
        </div>
        <div className="list" id="palette-list" role="listbox" aria-label="Results">
          {entries.length === 0 && <div className="empty-note">{q ? `Nothing matches${kind ? ` in ${KINDS[kind].label.toLowerCase()}` : ''}.` : 'Nothing here yet.'}</div>}
          {entries.map((e, i) => (
            <Fragment key={e.key}>
            {e.group !== entries[i - 1]?.group && <div className="menu-head" role="presentation">{e.group}</div>}
            <button id={`palette-${i}`} role="option" aria-selected={i === sel} tabIndex={-1} className={`opt ${i === sel ? 'sel' : ''}`} ref={(el) => { if (i === sel) el?.scrollIntoView({ block: 'nearest' }); }} onMouseMove={() => setSel(i)} onClick={() => pick(i)}>
              <e.icon size={15} />
              <span className="main"><span>{e.label}</span>{e.said && <span className="d">{e.said}</span>}</span>
              {e.hint && <span className="d">{e.hint}</span>}
            </button>
            </Fragment>
          ))}
        </div>
        <footer><span><kbd>↑</kbd> <kbd>↓</kbd> move</span><span><kbd>Tab</kbd> kind</span><span><kbd>Enter</kbd> open</span><span><kbd>Esc</kbd> close</span></footer>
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
