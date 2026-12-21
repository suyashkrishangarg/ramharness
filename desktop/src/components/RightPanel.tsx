import { useMemo, useState } from 'react';
import { openPath, revealItemInDir } from '@tauri-apps/plugin-opener';
import { joinPath, native } from '../lib/bridge';
import { highlight, languageOf } from '../lib/markdown';
import { useStore } from '../lib/store';
import { diffStats } from '../lib/transcript';
import { ArtifactPanel } from './Artifacts';
import { CopyButton, DiffView, formatTokens } from './common';
import { MODES } from './Composer';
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
        <div style={{ display: 'flex', alignItems: 'center', gap: 6, margin: '0 0 8px' }}>
          <button className="icon-btn sm" title="Back" onClick={() => setPreview(null)}>
            <Icon.Chevron size={14} style={{ transform: 'rotate(180deg)' }} />
          </button>
          <span style={{ font: '12.5px var(--mono)', flex: 1, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{preview.path}</span>
          <button className="btn sm" onClick={() => mention(preview.path)}>
            <Icon.At size={13} /> Mention
          </button>
          <button className="icon-btn sm" title="Open" onClick={() => void openPath(joinPath(project, preview.path))}>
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
              <Icon.File size={14} /> <span style={{ fontFamily: 'var(--mono)', fontSize: 12 }}>{f.path}</span>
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
  if (!chat) return null;
  const changes = chat.transcript.changes();
  if (!changes.length) return <div className="empty-note">Files the agent edits in this chat show up here, with their diffs.</div>;
  return (
    <>
      {changes.map((c) => {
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
              <DiffView key={i} change={ch} />
            ))}
          </div>
        );
      })}
    </>
  );
}

function Tasks() {
  const s = useStore();
  const todos = s.active()?.transcript.todos ?? [];
  if (!todos.length) return <div className="empty-note">When the agent plans its work with a task list, you can follow it here.</div>;
  const done = todos.filter((t) => t.status === 'completed').length;
  return (
    <>
      <div className="faint" style={{ fontSize: 12.5, marginBottom: 6 }}>{done} of {todos.length} done</div>
      {todos.map((t, i) => (
        <div key={i} className={`todo ${t.status}`}>
          <span className="box">{t.status === 'completed' && <Icon.Check size={12} />}{t.status === 'in_progress' && <span className="dot busy" style={{ width: 6, height: 6 }} />}</span>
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

const TITLES = { artifacts: 'Artifacts', files: 'Files', changes: 'Changes', tasks: 'Tasks', info: 'Details' } as const;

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
  const tabs = (Object.keys(TITLES) as (keyof typeof TITLES)[]).filter((k) => k !== 'artifacts' || s.rightPanel === k || (chat && s.artifacts(chat).length > 0));
  return (
    <aside className="right" aria-label={TITLES[s.rightPanel]} style={{ width: s.rightWidth }}>
      <Grip />
      <div className="right-head">
        <div className="seg panel-tabs" role="tablist">
          {tabs.map((k) => (
            <button key={k} role="tab" aria-selected={s.rightPanel === k} className={s.rightPanel === k ? 'on' : ''} onClick={() => s.showPanel(k)}>
              {TITLES[k]}
            </button>
          ))}
        </div>
        <span style={{ flex: 1 }} />
        {s.rightPanel === 'files' && s.activeProject && (
          <button className="icon-btn sm" title="Refresh" onClick={() => void s.loadFiles(s.activeProject!)}>
            <Icon.Retry size={14} />
          </button>
        )}
        <button className="icon-btn sm" title="Close" onClick={() => s.setRight(null)}>
          <Icon.X size={15} />
        </button>
      </div>
      {s.rightPanel === 'artifacts' && chat && <ArtifactPanel chat={chat} />}
      {s.rightPanel !== 'artifacts' && <div className="right-body">
        {s.rightPanel === 'files' && <Files />}
        {s.rightPanel === 'changes' && <Changes />}
        {s.rightPanel === 'tasks' && <Tasks />}
        {s.rightPanel === 'info' && <Info />}
      </div>}
    </aside>
  );
}
