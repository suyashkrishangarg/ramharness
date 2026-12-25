// The list of chats, the way to the other pages, and the app's own menu.

import { useEffect, useMemo, useState } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import type { ShortcutId } from '../lib/shortcuts';
import { type SessionRow, useStore } from '../lib/store';
import { Nav } from './Chrome';
import { Menu, type MenuEntry } from './Menu';
import { chatEntries } from './chat-actions';
import { confirmAction, relativeDay } from './common';
import * as Icon from './icons';

const REPO = 'https://github.com/suyashkrishangarg/ramharness';
const PAGE = 40;

/** A title that turns into a field to rename the chat in. */
export function ChatTitle({ id, title, editing, onDone }: { id: string; title: string; editing: boolean; onDone: () => void }) {
  const s = useStore();
  if (!editing) return <>{title}</>;
  return (
    <input
      autoFocus
      aria-label="Chat name"
      defaultValue={title}
      onFocus={(e) => e.target.select()}
      onClick={(e) => e.stopPropagation()}
      onBlur={(e) => {
        const name = e.target.value.trim();
        if (name && name !== title) s.setMeta(id, { title: name, renamed: true });
        onDone();
      }}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === 'Enter') e.currentTarget.blur();
        if (e.key === 'Escape') {
          e.currentTarget.value = title;
          e.currentTarget.blur();
        }
      }}
    />
  );
}

function ChatRow({ id }: { id: string }) {
  const s = useStore();
  const [menu, setMenu] = useState(false);
  const [editing, setEditing] = useState(false);
  const title = s.titleFor(id) ?? '…';
  const chat = s.openChat(id);
  const active = s.view === 'chat' && s.active()?.sessionId === id;
  const waiting = !!chat && chat.approvals.length + chat.questions.length > 0;
  const picked = s.picked?.has(id);
  const open = (e?: React.MouseEvent) => (s.picked || e?.ctrlKey || e?.metaKey ? s.pick(id) : void s.openSession(id));
  const project = s.projectAt(s.meta[id]?.project)?.name;
  return (
    <div
      role="button"
      tabIndex={0}
      className={`chat-row ${active ? 'on' : ''} ${menu ? 'menu-open' : ''}`}
      aria-current={active || undefined}
      aria-pressed={s.picked ? picked : undefined}
      title={project ? `${title}\n${project}` : title}
      onClick={open}
      onDoubleClick={() => setEditing(true)}
      onKeyDown={(e) => {
        if (e.key === 'Enter') open();
        if (e.key === 'F2') setEditing(true);
      }}
      onContextMenu={(e) => {
        e.preventDefault();
        setMenu(true);
      }}
    >
      {s.picked && <span className={`tick ${picked ? 'on' : ''}`} aria-hidden="true">{picked && <Icon.Check size={12} />}</span>}
      <span className="t"><ChatTitle id={id} title={title} editing={editing} onDone={() => setEditing(false)} /></span>
      {waiting ? (
        <span className="mark wait" title="Needs you">?</span>
      ) : chat?.busy ? (
        <span className="spin mark" role="img" aria-label="Working" />
      ) : (
        s.meta[id]?.unread && !active && <span className="mark unread" role="img" aria-label="Not read yet" />
      )}
      {!s.picked && <Menu title="More" className="icon-btn sm row-menu" width={210} items={() => chatEntries(id, () => setEditing(true))} open={menu} onOpen={setMenu}>
        <Icon.Dots size={16} />
      </Menu>}
    </div>
  );
}

function Group({ label, rows, folded = false, children }: { label: string; rows: SessionRow[]; folded?: boolean; children?: React.ReactNode }) {
  const s = useStore();
  const [open, setOpen] = useState(!folded);
  const [max, setMax] = useState(PAGE);
  const shown = open ? rows.slice(0, max) : [];
  useEffect(() => {
    void s.fillTitles(shown.map((r) => r.session_id));
  }, [rows, open, max]);
  if (!rows.length && !children) return null;
  return (
    <section className="side-group">
      <div className="side-label">
        <button onClick={() => setOpen(!open)} aria-expanded={open}>
          {label}
          <Icon.ChevronDown size={13} style={{ transform: open ? undefined : 'rotate(-90deg)' }} />
        </button>
        {children}
      </div>
      {shown.map((r) => <ChatRow key={r.session_id} id={r.session_id} />)}
      {open && rows.length > max && (
        <button className="side-more" onClick={() => setMax(max + PAGE)}>Show more</button>
      )}
    </section>
  );
}

/** Which chats to list, and how. */
function ListMenu() {
  const s = useStore();
  const { scope, group, archived } = s.list;
  return (
    <Menu
      title="Filter and group"
      className="icon-btn sm"
      align="end"
      items={() => [
        { heading: 'Show' },
        { label: 'All folders', on: scope === 'all' && !archived, run: () => s.setList({ scope: 'all', archived: false }) },
        { label: s.activeProject ? 'This folder' : 'Without a folder', on: scope === 'project' && !archived, run: () => s.setList({ scope: 'project', archived: false }) },
        { label: 'Archived', on: archived, run: () => s.setList({ archived: true }) },
        'line',
        { heading: 'Group by' },
        { label: 'Date', on: group === 'date', run: () => s.setList({ group: 'date' }) },
        { label: 'Folder', on: group === 'project', run: () => s.setList({ group: 'project' }) },
        'line',
        { label: 'Choose several chats', icon: Icon.Tasks, kbd: 'Ctrl click', run: () => s.pick() },
      ]}
    >
      <Icon.Filter size={15} />
    </Menu>
  );
}

function Chats() {
  const s = useStore();
  const { scope, group, archived } = s.list;
  const { pinned, groups, loose } = useMemo(() => {
    const pinned: SessionRow[] = [];
    const loose: SessionRow[] = [];
    const groups = new Map<string, SessionRow[]>();
    for (const r of [...s.sessions].sort((a, b) => b.updated_at_ms - a.updated_at_ms)) {
      const meta = s.meta[r.session_id];
      if (!!meta?.archived !== archived) continue;
      if (!meta?.project) {
        loose.push(r);
        continue;
      }
      if (scope === 'project' && s.homeOf(meta.project) !== s.folder) continue;
      if (meta.pinned) {
        pinned.push(r);
        continue;
      }
      const key = group === 'date' ? relativeDay(r.updated_at_ms) : (s.projectAt(meta.project)?.name ?? (meta.project === s.looseFolder ? 'No folder' : 'Other folders'));
      const list = groups.get(key);
      if (list) list.push(r);
      else groups.set(key, [r]);
    }
    return { pinned, groups: [...groups.entries()], loose };
  }, [s.sessions, s.meta, s.activeProject, s.projects, scope, group, archived]);

  const none = !pinned.length && !groups.length;
  return (
    <div className="side-scroll">
      <Group label="Pinned" rows={pinned} />
      {groups.map(([label, rows], i) => (
        <Group key={label} label={archived && group === 'date' ? `Archived, ${label.toLowerCase()}` : label} rows={rows}>
          {i === 0 && <ListMenu />}
        </Group>
      ))}
      {none && (
        <>
          <div className="side-label"><span>{archived ? 'Archived' : 'Chats'}</span><ListMenu /></div>
          <div className="side-empty">{archived ? 'Chats you archive are kept here.' : 'Chats you start will show up here.'}</div>
        </>
      )}
      {!archived && <Group label="From the terminal" rows={loose} folded />}
    </div>
  );
}

/** What to do with the ticked chats. */
function PickBar() {
  const s = useStore();
  if (!s.picked) return null;
  const ids = [...s.picked];
  const archived = s.list.archived;
  const some = ids.length > 0;
  const many = ids.length === 1 ? 'this chat' : `these ${ids.length} chats`;
  return (
    <div className="pick-bar" role="toolbar" aria-label="Chosen chats">
      <span>{ids.length} chosen</span>
      <button className="icon-btn sm" disabled={!some} title={archived ? 'Bring back from the archive' : 'Archive'} onClick={() => { ids.forEach((id) => s.archive(id, !archived)); s.endPick(); }}>
        <Icon.Archive size={16} />
      </button>
      <button
        className="icon-btn sm"
        disabled={!some}
        title="Delete…"
        onClick={() => void confirmAction(`Delete ${many}? The history is removed from disk.`, 'Delete', true).then(async (ok) => {
          if (!ok) return;
          s.endPick();
          for (const id of ids) await s.deleteSession(id);
        })}
      >
        <Icon.Trash size={16} />
      </button>
      <button className="btn sm" onClick={() => s.endPick()}>Done</button>
    </div>
  );
}

const DOWNLOAD = 'https://ramyaai.tech/download';

function UpdateNote() {
  const s = useStore();
  const state = s.updater.state;
  if (state.phase === 'installing') {
    return (
      <div className="update-note" role="status">
        <span>
          <b>Installing the update…</b>
          <span className="d">The app restarts by itself</span>
        </span>
      </div>
    );
  }
  if (state.phase !== 'ready') return null;
  const busy = s.anyBusy();
  if (state.failed) {
    return (
      <div className="update-note" title={state.failed}>
        <span>
          <b>The update was not installed</b>
          <span className="d">
            <button className="link" disabled={busy} onClick={() => void s.restartToUpdate()}>Try again</button>
            {' or '}
            <button className="link" onClick={() => void openUrl(DOWNLOAD)}>download version {state.version}</button>
          </span>
        </span>
      </div>
    );
  }
  return (
    <button
      className="update-note"
      disabled={busy}
      title={busy ? 'Waits until the running turn finishes' : 'Installs the update and restarts the app'}
      onClick={() => void s.restartToUpdate()}
    >
      <span>
        <b>{busy ? 'Update after this turn' : 'Restart to update'}</b>
        <span className="d">Version {state.version} is ready</span>
      </span>
      <Icon.Chevron size={15} />
    </button>
  );
}

const ENGINE = { ready: 'Engine running', starting: 'Engine starting…', error: 'Engine problem', none: 'Engine not started' } as const;

function AppMenu() {
  const s = useStore();
  const engine = s.exe ? s.engineStatus(s.folder) : 'error';
  const theme = (id: typeof s.settings.theme, label: string, icon: typeof Icon.Sun): MenuEntry => ({
    label, icon, on: s.settings.theme === id, run: () => s.update({ theme: id }),
  });
  return (
    <Menu
      className="app-menu"
      side="up"
      width={252}
      title={s.engineError ?? undefined}
      items={() => [
        { label: 'Settings', icon: Icon.Gear, kbd: s.keysFor('settings'), run: () => s.openSettings('general') },
        { label: 'Keyboard shortcuts', icon: Icon.Keyboard, run: () => s.openSettings('shortcuts') },
        {
          label: 'Theme',
          icon: s.dark ? Icon.Moon : Icon.Sun,
          value: { light: 'Light', dark: 'Dark', system: 'System' }[s.settings.theme],
          sub: () => [theme('light', 'Light', Icon.Sun), theme('dark', 'Dark', Icon.Moon), theme('system', 'Same as the system', Icon.Window)],
        },
        'line',
        { label: 'Guide', icon: Icon.Book, run: () => void openUrl(`${REPO}/blob/main/docs/guide.md`) },
        { label: 'Report a problem', icon: Icon.Comment, run: () => void openUrl(`${REPO}/issues/new`) },
        { label: "What's new", icon: Icon.Spark, run: () => void openUrl(`${REPO}/releases`) },
        { label: 'About and updates', icon: Icon.Info, run: () => s.openSettings('about') },
        { label: ENGINE[engine], icon: Icon.Cpu, run: () => s.openSettings('engine') },
      ]}
    >
      <Icon.Mark size={20} />
      <span className="name">ramharness</span>
      {engine === 'starting' && <span className="d">Starting…</span>}
      {engine === 'error' && <span className="d bad">Engine problem</span>}
      <Icon.ChevronDown size={14} className="end" />
    </Menu>
  );
}

export function Sidebar() {
  const s = useStore();
  const item = (label: string, icon: typeof Icon.Plus, run: () => void, on = false, kbd?: ShortcutId) => {
    const I = icon;
    return (
      <button className={`side-item ${on ? 'on' : ''}`} aria-current={on || undefined} onClick={run}>
        <I size={17} /> {label} {kbd && <span className="kbd">{s.keysFor(kbd)}</span>}
      </button>
    );
  };
  const fresh = s.view === 'chat' && !s.active()?.sessionId && !s.active()?.busy;
  return (
    <aside className={`sidebar ${s.sidebar ? '' : 'closed'}`} aria-label="Chats" {...(s.sidebar ? {} : { inert: '' })}>
      <div className="side-top" data-tauri-drag-region><Nav /></div>
      <nav className="side-actions" aria-label="Pages">
        {item('New chat', Icon.Plus, () => s.newChat(), fresh, 'new')}
        {item('Search', Icon.Search, () => s.setPalette(true), false, 'search')}
        {item('Library', Icon.Library, () => s.setView('library'), s.view === 'library')}
        {item('Scheduled', Icon.Clock, () => s.setView('scheduled'), s.view === 'scheduled')}
        {item('Plugins', Icon.Plug, () => s.openSettings('plugins'), s.view === 'plugins')}
      </nav>
      <Chats />
      <PickBar />
      <UpdateNote />
      <AppMenu />
    </aside>
  );
}
