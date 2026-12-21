import { useEffect, useMemo, useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { type SessionRow, store, useStore } from '../lib/store';
import { confirmAction, relativeDay, useDismiss } from './common';
import * as Icon from './icons';

export async function pickProject(): Promise<void> {
  const dir = await openDialog({ directory: true, title: 'Open a project folder' });
  if (typeof dir === 'string') store.addProject(dir);
}

function ProjectMenu({ onClose }: { onClose: () => void }) {
  const s = useStore();
  const ref = useDismiss<HTMLDivElement>(true, onClose);
  return (
    <div className="pop down" ref={ref} style={{ left: 10, right: 10 }}>
      <div className="pop-label">Projects</div>
      {s.projects.map((p) => (
        <div key={p.path} style={{ display: 'flex', alignItems: 'center' }}>
          <button
            className="opt"
            onClick={() => {
              s.selectProject(p.path);
              onClose();
            }}
          >
            <Icon.Folder size={15} />
            <span className="main">
              <span>{p.name}</span>
              <span className="d">{p.path}</span>
            </span>
            {s.activeProject === p.path && <Icon.Check size={15} className="tick" />}
          </button>
          <button className="icon-btn sm" title="Remove from list" onClick={() => s.removeProject(p.path)}>
            <Icon.X size={13} />
          </button>
        </div>
      ))}
      {s.projects.length > 0 && <div className="menu-sep" />}
      <button
        className="opt"
        onClick={() => {
          onClose();
          void pickProject();
        }}
      >
        <Icon.Plus size={15} /> Open folder…
      </button>
    </div>
  );
}

function RowMenu({ id, onRename, onClose }: { id: string; onRename: () => void; onClose: () => void }) {
  const s = useStore();
  const ref = useDismiss<HTMLDivElement>(true, onClose);
  const pinned = !!s.meta[id]?.pinned;
  return (
    <div className="pop down" ref={ref} style={{ right: 0, minWidth: 180 }}>
      <button className="opt" onClick={() => { s.setMeta(id, { pinned: !pinned }); onClose(); }}>
        <Icon.Pin size={15} /> {pinned ? 'Unpin' : 'Pin'}
      </button>
      <button className="opt" onClick={() => { onRename(); onClose(); }}>
        <Icon.Pencil size={15} /> Rename
      </button>
      <div className="menu-sep" />
      <button
        className="opt danger"
        onClick={() => {
          onClose();
          void confirmAction('Delete this chat? Its history is removed from disk.', 'Delete', true).then((ok) => { if (ok) void s.deleteSession(id); });
        }}
      >
        <Icon.Trash size={15} /> Delete
      </button>
    </div>
  );
}

function ChatRow({ row, active, busy }: { row: SessionRow; active: boolean; busy: boolean }) {
  const s = useStore();
  const [menu, setMenu] = useState(false);
  const [editing, setEditing] = useState(false);
  const title = s.titleFor(row.session_id) ?? '…';
  return (
    <div style={{ position: 'relative' }}>
      <div
        role="button"
        tabIndex={0}
        className={`chat-row ${active ? 'on' : ''}`}
        onClick={() => void s.openSession(row.session_id)}
        onKeyDown={(e) => e.key === 'Enter' && void s.openSession(row.session_id)}
        title={title}
      >
        {busy && <span className="dot busy" />}
        {s.meta[row.session_id]?.pinned && !busy && <Icon.Pin size={12} className="faint" />}
        <span className="t">
          {editing ? (
            <input
              autoFocus
              defaultValue={title}
              onClick={(e) => e.stopPropagation()}
              onBlur={(e) => {
                const v = e.target.value.trim();
                if (v) s.setMeta(row.session_id, { title: v, renamed: true });
                setEditing(false);
              }}
              onKeyDown={(e) => {
                if (e.key === 'Enter') (e.target as HTMLInputElement).blur();
                if (e.key === 'Escape') setEditing(false);
              }}
            />
          ) : (
            title
          )}
        </span>
        <button
          className="icon-btn sm row-menu"
          title="More"
          onClick={(e) => {
            e.stopPropagation();
            setMenu(!menu);
          }}
        >
          <Icon.Dots size={15} />
        </button>
      </div>
      {menu && <RowMenu id={row.session_id} onRename={() => setEditing(true)} onClose={() => setMenu(false)} />}
    </div>
  );
}

export function Sidebar() {
  const s = useStore();
  const [projMenu, setProjMenu] = useState(false);
  const [showOther, setShowOther] = useState(false);
  const project = s.projects.find((p) => p.path === s.activeProject);
  const active = s.active();
  const busyIds = new Set([...s.chats.values()].filter((c) => c.busy && c.sessionId).map((c) => c.sessionId!));

  const { pinned, groups, other } = useMemo(() => {
    const mine: SessionRow[] = [];
    const rest: SessionRow[] = [];
    for (const r of s.sessions) {
      const p = s.meta[r.session_id]?.project;
      if (p === s.activeProject) mine.push(r);
      else if (!p) rest.push(r);
    }
    const pinned = mine.filter((r) => s.meta[r.session_id]?.pinned);
    const groups = new Map<string, SessionRow[]>();
    for (const r of mine) {
      if (s.meta[r.session_id]?.pinned) continue;
      const k = relativeDay(r.updated_at_ms);
      groups.set(k, [...(groups.get(k) ?? []), r]);
    }
    return { pinned, groups: [...groups.entries()], other: rest };
  }, [s.sessions, s.meta, s.activeProject]);

  // Titles for the rows on screen.
  useEffect(() => {
    const ids = [...pinned, ...groups.flatMap(([, rows]) => rows), ...(showOther ? other : [])].map((r) => r.session_id);
    void s.fillTitles(ids);
  }, [pinned, groups, other, showOther]);

  const engine = s.engineStatus(s.activeProject);

  return (
    <aside className={`sidebar ${s.sidebar ? '' : 'closed'}`} aria-label="Chats">
      <div className="side-top">
        <div className="brand">
          <Icon.Mark size={22} />
          ramharness
        </div>
      </div>

      <div style={{ position: 'relative' }}>
        <button className="project-switch" onClick={() => setProjMenu(!projMenu)}>
          <Icon.Folder size={17} />
          <span className="meta">
            <div className="pname">{project?.name ?? 'No project open'}</div>
            <div className="ppath">{project?.path ?? 'Choose a folder to work in'}</div>
          </span>
          <Icon.ChevronDown size={14} className="faint" />
        </button>
        {projMenu && <ProjectMenu onClose={() => setProjMenu(false)} />}
      </div>

      <div className="side-actions">
        <button className="side-item new" onClick={() => s.newChat()}>
          <Icon.Plus size={17} /> New chat <span className="kbd">Ctrl N</span>
        </button>
        <button className="side-item" onClick={() => s.setPalette(true)}>
          <Icon.Search size={17} /> Search <span className="kbd">Ctrl K</span>
        </button>
        <button className={`side-item ${s.view === 'library' ? 'on' : ''}`} onClick={() => s.setView('library')}>
          <Icon.Library size={17} /> Library
        </button>
        <button className={`side-item ${s.view === 'scheduled' ? 'on' : ''}`} onClick={() => s.setView('scheduled')}>
          <Icon.Clock size={17} /> Scheduled
        </button>
        <button className="side-item" onClick={() => s.openSettings('plugins')}>
          <Icon.Plug size={17} /> Plugins and skills
        </button>
      </div>

      <div className="side-scroll">
        {pinned.length > 0 && (
          <div className="side-group">
            <div className="side-label">Pinned</div>
            {pinned.map((r) => (
              <ChatRow key={r.session_id} row={r} active={s.view === 'chat' && active?.sessionId === r.session_id} busy={busyIds.has(r.session_id)} />
            ))}
          </div>
        )}
        {groups.map(([label, rows]) => (
          <div className="side-group" key={label}>
            <div className="side-label">{label}</div>
            {rows.map((r) => (
              <ChatRow key={r.session_id} row={r} active={s.view === 'chat' && active?.sessionId === r.session_id} busy={busyIds.has(r.session_id)} />
            ))}
          </div>
        ))}
        {!pinned.length && !groups.length && (
          <div className="side-empty">{project ? 'Chats in this project will show up here.' : 'Open a project folder to begin.'}</div>
        )}
        {other.length > 0 && (
          <div className="side-group">
            <button className="side-label" style={{ width: '100%' }} onClick={() => setShowOther(!showOther)}>
              <span>Earlier chats, no project ({other.length})</span>
              <Icon.ChevronDown size={13} style={{ transform: showOther ? 'rotate(180deg)' : undefined }} />
            </button>
            {showOther &&
              other.map((r) => (
                <ChatRow key={r.session_id} row={r} active={s.view === 'chat' && active?.sessionId === r.session_id} busy={busyIds.has(r.session_id)} />
              ))}
          </div>
        )}
      </div>

      {s.updater.state.phase === 'ready' && (
        <div className="update-note" role="status">
          <span>Version {s.updater.state.version} is ready.</span>
          <button
            className="btn sm"
            disabled={s.anyBusy()}
            title={s.anyBusy() ? 'Waits until the running turn finishes' : 'Installs the update and restarts the app'}
            onClick={() => void s.restartToUpdate()}
          >
            {s.anyBusy() ? 'After this turn' : 'Restart to update'}
          </button>
        </div>
      )}
      <div className="side-foot">
        <div className="engine-chip" title={s.engineError ?? s.exe ?? ''}>
          <span className={`dot ${engine === 'ready' ? 'ok' : engine === 'starting' ? 'busy' : engine === 'error' ? 'err' : ''}`} />
          <span>
            {engine === 'ready' ? 'Engine ready' : engine === 'starting' ? 'Starting engine…' : engine === 'error' ? 'Engine problem' : s.exe ? 'Engine idle' : 'Engine not found'}
          </span>
        </div>
        <button
          className="icon-btn"
          title="Theme"
          onClick={() => s.toggleTheme()}
        >
          {s.dark ? <Icon.Sun size={17} /> : <Icon.Moon size={17} />}
        </button>
        <button className="icon-btn" title="Settings (Ctrl+,)" onClick={() => s.openSettings('general')}>
          <Icon.Gear size={17} />
        </button>
      </div>
    </aside>
  );
}
