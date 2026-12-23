import { Suspense, lazy, useEffect, useMemo, useState } from 'react';
import { openPath, revealItemInDir } from '@tauri-apps/plugin-opener';
import type { LineNote } from '../lib/attach';
import type { Chat } from '../lib/chat';
import { joinPath, native } from '../lib/bridge';
import { highlight, languageOf } from '../lib/markdown';
import { useStore } from '../lib/store';
import { diffStats } from '../lib/transcript';
import { ArtifactPanel } from './Artifacts';
import { CopyButton, type DiffNotes, DiffView, formatTokens } from './common';
import { MODES } from './Composer';
import { GitChanges } from './GitChanges';
import { Menu } from './Menu';
import { Preview } from './Preview';
import { SideChat } from './SideChat';
import * as Icon from './icons';

interface Node {
  name: string;
  path: string;
  dir: boolean;
  children: Node[];
}

function buildTree(entries: { path: string; dir: boolean }[]): Node[] {
  const root: Node = { name: '', path: '', dir: true, children: [] };
  const index = new Map<string, Node>([['', root]]);
  const sorted = [...entries].sort((a, b) => a.path.localeCompare(b.path));
  for (const e of sorted) {
    const parent = index.get(e.path.includes('/') ? e.path.slice(0, e.path.lastIndexOf('/')) : '') ?? root;
    const node: Node = { name: e.path.split('/').pop()!, path: e.path, dir: e.dir, children: [] };
    parent.children.push(node);
    if (e.dir) index.set(e.path, node);
  }
  const sort = (n: Node) => {
    n.children.sort((a, b) => (a.dir === b.dir ? a.name.localeCompare(b.name) : a.dir ? -1 : 1));
    n.children.forEach(sort);
  };
  sort(root);
  return root.children;
}

function Tree({ nodes, depth, open, toggle, onFile }: { nodes: Node[]; depth: number; open: Set<string>; toggle: (p: string) => void; onFile: (p: string) => void }) {
  return (
    <>
      {nodes.map((n) => (
        <div key={n.path}>
          <button className="tree-row" style={{ paddingLeft: 8 + depth * 14 }} onClick={() => (n.dir ? toggle(n.path) : onFile(n.path))}>
            {n.dir ? <Icon.Chevron size={12} className={`chev ${open.has(n.path) ? 'open' : ''}`} /> : <span style={{ width: 12 }} />}
            {n.dir ? <Icon.Folder size={14} /> : <Icon.File size={14} />}
            <span>{n.name}</span>
          </button>
          {n.dir && open.has(n.path) && <Tree nodes={n.children} depth={depth + 1} open={open} toggle={toggle} onFile={onFile} />}
        </div>
      ))}
    </>
  );
}

function Files() {
  const s = useStore();
  const chat = s.active();
  const project = chat?.project ?? s.activeProject ?? '';
  const files = s.files.get(project);
  const tree = useMemo(() => buildTree(files ?? []), [files]);
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [preview, setPreview] = useState<{ path: string; text: string } | null>(null);
  const [filter, setFilter] = useState('');

  const show = async (path: string) => {
    const text = await native.readText(joinPath(project, path)).catch(() => null);
    setPreview({ path, text: text === null ? '(could not read this file)' : text.length > 200000 ? text.slice(0, 200000) + '\n…' : text });
  };
  const mention = (path: string) => {
    if (!chat) return;
    chat.draft = `${chat.draft}${chat.draft && !chat.draft.endsWith(' ') ? ' ' : ''}@${path} `;
    s.emit();
    s.toast(`Added @${path} to your message`);
  };

  if (preview) {
    const lang = languageOf(preview.path);
    return (
      <>
        <div className="file-bar">
          <button className="icon-btn sm" title="Back" onClick={() => setPreview(null)}>
            <Icon.Chevron size={14} style={{ transform: 'rotate(180deg)' }} />
          </button>
          <span className="path">{preview.path}</span>
          <button className="btn sm" onClick={() => mention(preview.path)}>
            <Icon.At size={13} /> Mention
          </button>
          <button className="icon-btn sm" title={s.editors[0] ? `Open in ${s.editors[0][1]}` : 'Open'} onClick={() => void (s.editors[0] ? s.openInEditor(project, joinPath(project, preview.path)) : openPath(joinPath(project, preview.path)))}>
            <Icon.External size={14} />
          </button>
        </div>
        <div className="code" style={{ margin: 0 }}>
          <pre>
            <code className="hljs" dangerouslySetInnerHTML={{ __html: preview.text.length < 120000 ? highlight(preview.text, lang) : preview.text.replace(/</g, '&lt;') }} />
          </pre>
        </div>
      </>
    );
  }

  const matches = filter ? (files ?? []).filter((f) => !f.dir && f.path.toLowerCase().includes(filter.toLowerCase())).slice(0, 200) : null;
  return (
    <>
      <input className="input" placeholder="Filter files" value={filter} onChange={(e) => setFilter(e.target.value)} style={{ marginBottom: 8 }} />
      {!files && <div className="empty-note">Reading the project…</div>}
      {matches
        ? matches.map((f) => (
            <button key={f.path} className="tree-row" onClick={() => void show(f.path)}>
              <Icon.File size={14} /> <span className="path">{f.path}</span>
            </button>
          ))
        : (
          <Tree
            nodes={tree}
            depth={0}
            open={open}
            toggle={(p) => {
              const next = new Set(open);
              if (next.has(p)) next.delete(p);
              else next.add(p);
              setOpen(next);
            }}
            onFile={(p) => void show(p)}
          />
        )}
    </>
  );
}

function Changes() {
  const s = useStore();
  const chat = s.active();
  const [git, setGit] = useState(false);
  if (!chat) return null;
  const changes = chat.transcript.changes();
  const setNotes = (list: LineNote[]) => {
    chat.notes = list;
    s.emit();
  };
  const notes = (path: string): DiffNotes => ({
    list: chat.notes.filter((n) => n.path === path),
    add: (line, text) => setNotes([...chat.notes, { path, line, text }]),
    remove: (note) => setNotes(chat.notes.filter((n) => n !== note)),
  });
  return (
    <>
      <div className="seg changes-of" role="group" aria-label="Which changes">
        <button className={git ? '' : 'on'} aria-pressed={!git} onClick={() => setGit(false)}>This chat</button>
        <button className={git ? 'on' : ''} aria-pressed={git} onClick={() => setGit(true)}>Not committed</button>
      </div>
      {git && <GitChanges chat={chat} notes={notes} />}
      {!git && !changes.length && <div className="empty-note">Files the agent edits in this chat show up here, with their diffs.</div>}
      {!git && changes.map((c) => {
        const st = c.changes.reduce((a, ch) => {
          const d = diffStats(ch);
          return { add: a.add + d.add, del: a.del + d.del };
        }, { add: 0, del: 0 });
        return (
          <div key={c.path} className="change-file">
            <div className="h">
              <span title={c.path}>{c.path}</span>
              <span className="stat-add">+{st.add}</span>
              <span className="stat-del">−{st.del}</span>
              {c.changes[0].kind !== 'patch' && (
                <button className="icon-btn sm" title="Show in folder" onClick={() => void revealItemInDir(joinPath(chat.project, c.path)).catch(() => undefined)}>
                  <Icon.External size={13} />
                </button>
              )}
            </div>
            {c.changes.map((ch, i) => (
              <DiffView key={i} change={ch} notes={notes(c.path)} />
            ))}
          </div>
        );
      })}
    </>
  );
}

interface Mate { name: string; agent_type?: string | null; working: boolean }

/** The agent's teammates, with a line to each. */
function Team({ mates, chat }: { mates: Mate[]; chat: Chat }) {
  const s = useStore();
  const [to, setTo] = useState('');
  const [text, setText] = useState('');
  const send = async () => {
    if (!text.trim() || !(await s.writeToMate(chat, to, text.trim()))) return;
    setTo('');
    setText('');
  };
  return (
    <section className="team" aria-label="Teammates">
      <div className="d">Teammates</div>
      {mates.map((m) => (
        <div key={m.name} className="mate">
          <Icon.Bot size={15} />
          <span className="txt">{m.name}{m.agent_type && <span className="d"> {m.agent_type}</span>}</span>
          <span className="d">{m.working ? 'Working' : 'Waiting'}</span>
          <button className="btn sm" aria-expanded={to === m.name} onClick={() => setTo(to === m.name ? '' : m.name)}>Write</button>
          {to === m.name && (
            <form onSubmit={(e) => { e.preventDefault(); void send(); }}>
              <input className="input" autoFocus aria-label={`Message to ${m.name}`} placeholder={`Message to ${m.name}`} value={text} onChange={(e) => setText(e.target.value)} />
              <button className="btn sm" disabled={!text.trim()}>Send</button>
            </form>
          )}
        </div>
      ))}
    </section>
  );
}

function Tasks() {
  const s = useStore();
  const chat = s.active();
  const [mates, setMates] = useState<Mate[]>([]);
  const teams = s.settings.agentTeams;
  useEffect(() => {
    setMates([]);
    if (!teams || !chat) return;
    let on = true;
    const look = () => void s.team(chat).then((list) => on && setMates(list));
    look();
    const timer = setInterval(look, 2000);
    return () => {
      on = false;
      clearInterval(timer);
    };
  }, [teams, chat, s]);
  const todos = chat?.transcript.todos ?? [];
  const team = chat && mates.length > 0 && <Team mates={mates} chat={chat} />;
  if (!todos.length) return team || <div className="empty-note">When the agent plans its work with a task list, you can follow it here.</div>;
  const done = todos.filter((t) => t.status === 'completed').length;
  return (
    <>
      {team}
      <div className="d">{done} of {todos.length} done</div>
      {todos.map((t, i) => (
        <div key={i} className={`todo ${t.status}`}>
          <span className="box">{t.status === 'completed' && <Icon.Check size={12} />}</span>
          <span className="txt">{t.content}</span>
        </div>
      ))}
    </>
  );
}

function Info() {
  const s = useStore();
  const chat = s.active();
  if (!chat) return null;
  const t = chat.transcript;
  const mode = MODES.find((m) => m.id === chat.mode);
  return (
    <>
      <dl className="kv">
        <dt>Project</dt>
        <dd>{chat.project || '—'}</dd>
        <dt>Chat id</dt>
        <dd style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
          {chat.sessionId ?? 'not started'} {chat.sessionId && <CopyButton text={chat.sessionId} />}
        </dd>
        <dt>Model</dt>
        <dd>{t.model || chat.model || 'engine default'}</dd>
        <dt>Permissions</dt>
        <dd>{mode?.label}{chat.plan ? ' · plan first' : ''}</dd>
        <dt>Context</dt>
        <dd>{formatTokens(t.contextTokens)} tokens</dd>
        <dt>Total used</dt>
        <dd>{formatTokens(t.totalTokens)} tokens</dd>
        <dt>Engine</dt>
        <dd>{s.engineStatus(chat.project)}</dd>
      </dl>
      <div style={{ display: 'flex', gap: 8, marginTop: 18, flexWrap: 'wrap' }}>
        {chat.project && (
          <button className="btn sm" onClick={() => void openPath(chat.project)}>
            <Icon.Folder size={13} /> Open project folder
          </button>
        )}
        {chat.sessionId && s.sessionRoot && (
          <button className="btn sm" onClick={() => void openPath(joinPath(s.sessionRoot, chat.sessionId!))}>
            <Icon.File size={13} /> Open chat log folder
          </button>
        )}
      </div>
    </>
  );
}

const VIEWS = {
  side: { label: 'Side chat', icon: Icon.Comment, kbd: 'side' },
  changes: { label: 'Changes', icon: Icon.Diff, kbd: 'changes' },
  terminal: { label: 'Terminal', icon: Icon.Terminal, kbd: 'terminal' },
  preview: { label: 'Preview', icon: Icon.Globe, kbd: undefined },
  files: { label: 'Files', icon: Icon.Folder, kbd: 'files' },
  artifacts: { label: 'Artifacts', icon: Icon.Shapes, kbd: undefined },
  tasks: { label: 'Tasks', icon: Icon.Tasks, kbd: undefined },
  info: { label: 'Details', icon: Icon.Info, kbd: undefined },
} as const;

/** Panels that fill the space themselves. */
const OWN_BODY = new Set<keyof typeof VIEWS>(['artifacts', 'side', 'terminal', 'preview']);
const TerminalPane = lazy(() => import('./Terminal').then((m) => ({ default: m.TerminalPane })));

/** Drags the panel's left edge; the arrow keys move it too. */
function Grip() {
  const s = useStore();
  return (
    <div
      className="grip"
      role="separator"
      aria-orientation="vertical"
      aria-label="Panel width"
      aria-valuenow={s.rightWidth}
      tabIndex={0}
      onDoubleClick={() => s.setRightWidth(460)}
      onKeyDown={(e) => {
        if (e.key === 'ArrowLeft') s.setRightWidth(s.rightWidth + 24);
        if (e.key === 'ArrowRight') s.setRightWidth(s.rightWidth - 24);
      }}
      onPointerDown={(e) => {
        const el = e.currentTarget;
        el.setPointerCapture(e.pointerId);
        // A frame under the pointer would swallow the drag.
        document.body.classList.add('dragging');
        const move = (m: PointerEvent) => s.setRightWidth(window.innerWidth - m.clientX);
        const stop = () => {
          document.body.classList.remove('dragging');
          el.removeEventListener('pointermove', move);
        };
        el.addEventListener('pointermove', move);
        el.addEventListener('lostpointercapture', stop, { once: true });
      }}
    />
  );
}

export function RightPanel() {
  const s = useStore();
  const chat = s.active();
  if (!s.rightPanel) return null;
  const view = VIEWS[s.rightPanel];
  const counts: Partial<Record<keyof typeof VIEWS, number>> = chat
    ? { changes: chat.transcript.changes().length, artifacts: s.artifacts(chat).length, tasks: chat.transcript.todos.length }
    : {};
  return (
    <aside className="right" aria-label={view.label} style={{ width: s.rightWidth }}>
      <Grip />
      <header className="topbar" data-tauri-drag-region>
        <Menu
          className="title"
          title="Show something else here"
          items={() =>
            (Object.keys(VIEWS) as (keyof typeof VIEWS)[]).map((k) => ({
              label: counts[k] ? `${VIEWS[k].label} (${counts[k]})` : VIEWS[k].label,
              icon: VIEWS[k].icon,
              kbd: VIEWS[k].kbd && s.keysFor(VIEWS[k].kbd),
              on: s.rightPanel === k,
              run: () => s.showPanel(k),
            }))
          }
        >
          <span>{view.label}</span>
          <Icon.ChevronDown size={14} />
        </Menu>
        <span className="spacer" data-tauri-drag-region />
        {s.rightPanel === 'files' && s.activeProject && (
          <button className="icon-btn" title="Read the folder again" onClick={() => void s.loadFiles(s.activeProject!)}>
            <Icon.Retry size={15} />
          </button>
        )}
        <button className="icon-btn on" title={s.tip('Close this panel', 'panel')} onClick={() => s.togglePanel()}>
          <Icon.PanelRight size={17} />
        </button>
      </header>
      {s.rightPanel === 'artifacts' && chat && <ArtifactPanel chat={chat} />}
      {s.rightPanel === 'side' && chat && <SideChat key={chat.key} chat={chat} />}
      {s.rightPanel === 'terminal' && chat && (s.isTrusted(chat.project) ? <Suspense fallback={null}><TerminalPane chat={chat} /></Suspense> : <div className="right-body"><div className="empty-note">Trust this folder to open a terminal in it.</div></div>)}
      {s.rightPanel === 'preview' && chat && <Preview key={chat.key} chat={chat} />}
      {!OWN_BODY.has(s.rightPanel) && <div className="right-body">
        {s.rightPanel === 'files' && <Files />}
        {s.rightPanel === 'changes' && <Changes />}
        {s.rightPanel === 'tasks' && <Tasks />}
        {s.rightPanel === 'info' && <Info />}
      </div>}
    </aside>
  );
}
