// Artifacts: the card in the chat, the panel beside it and the library of all of them.

import { Suspense, lazy, useEffect, useMemo, useRef, useState } from 'react';
import { save as saveDialog } from '@tauri-apps/plugin-dialog';
import { openPath, openUrl } from '@tauri-apps/plugin-opener';
import { type Artifact, type ArtifactBlock, EXTENSIONS, KIND_NAMES, type ArtifactKind, dress, slug } from '../lib/artifacts';
import { fullPath, joinPath, native } from '../lib/bridge';
import { highlight } from '../lib/markdown';
import { stills } from '../lib/stills';
import { type Chat, type LibraryEntry, libraryKey, store, useStore } from '../lib/store';
import { CopyButton, Markdown, confirmAction, relativeDay } from './common';
import * as Icon from './icons';
import { LOOSE_STARTERS } from './starters';

const Mermaid = lazy(() => import('./Mermaid'));

export const KIND_ICONS: Record<ArtifactKind, typeof Icon.File> = { html: Icon.Window, svg: Icon.Shapes, mermaid: Icon.Flow, markdown: Icon.File };

/** The line in the chat that stands for an artifact. */
export function ArtifactCard({ chat, id, title, kind, open, live }: { chat: Chat; id: string; title: string; kind: ArtifactKind; open?: boolean; live?: boolean }) {
  const s = useStore();
  const I = KIND_ICONS[kind];
  const shown = s.rightPanel === 'artifacts' && s.artifactId === id;
  // Open the first one as it is written; later ones wait to be asked for.
  const fresh = live && (open || (id.startsWith('file:') && kind !== 'markdown'));
  useEffect(() => {
    if (fresh && s.active() === chat && s.view === 'chat' && s.rightPanel !== 'artifacts') s.showArtifact(chat, id);
  }, [fresh]);
  return (
    <button className={`artifact-card ${shown ? 'on' : ''}`} onClick={() => s.showArtifact(chat, id)}>
      <span className="thumb">{open && live ? <span className="spin" /> : <I size={18} />}</span>
      <span className="main">
        <span>{title}</span>
        <span className="d">{open && live ? 'Writing…' : open ? `${KIND_NAMES[kind]} · not finished` : KIND_NAMES[kind]}</span>
      </span>
      <span className="go">{shown ? 'Open' : 'Show'}</span>
    </button>
  );
}

/** A diagram is small enough to read in the chat itself. */
export function InlineDiagram({ chat, block, live }: { chat: Chat; block: ArtifactBlock; live: boolean }) {
  if (block.open) return <ArtifactCard chat={chat} id={block.id} title={block.title} kind="mermaid" open live={live} />;
  return (
    <div className="diagram">
      <div className="code-head">
        <span>{block.title}</span>
        <button className="code-copy" onClick={() => store.showArtifact(chat, block.id)}>
          Open
        </button>
      </div>
      <Suspense fallback={<div className="genui-loading">Drawing…</div>}>
        <Mermaid code={block.content} />
      </Suspense>
    </div>
  );
}

/** A page in its own origin. A `still` one runs no scripts: it is a picture. */
function Frame({ id, html, folder, onError, still }: { id: string; html: string; folder: string | null; onError: (text: string) => void; still?: boolean }) {
  const s = useStore();
  const [url, setUrl] = useState('');
  const frame = useRef<HTMLIFrameElement>(null);
  const network = s.settings.allowNetwork;
  const root = document.documentElement;
  const page = dress(html, root.dataset.theme === 'dark', (name) => getComputedStyle(root).getPropertyValue(name).trim());
  useEffect(() => {
    let live = true;
    native.artifactPut(slug(id), page, folder, network).then((u) => live && setUrl(u), (e) => live && onError(String(e)));
    return () => {
      live = false;
    };
  }, [id, page, folder, network]);
  useEffect(() => {
    const onMessage = (e: MessageEvent) => {
      if (e.source !== frame.current?.contentWindow || e.data?.ramharness !== 'artifact') return;
      if (e.data.type === 'error') onError(String(e.data.text).slice(0, 400));
      const link = String(e.data.url ?? '');
      if (e.data.type === 'open' && /^https?:\/\//.test(link)) {
        void confirmAction(`This page wants to open a link in your browser:\n\n${link.slice(0, 300)}`, 'Open link').then((ok) => ok && void openUrl(link));
      }
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, []);
  if (!url) return <div className="genui-loading">Loading…</div>;
  return <iframe key={url} ref={frame} className="artifact-frame" src={url} title={id} tabIndex={still ? -1 : undefined} sandbox={still ? '' : 'allow-scripts allow-forms allow-modals allow-pointer-lock'} />;
}

type ViewProps = { a: Pick<Artifact, 'id' | 'kind' | 'title'>; text: string; folder: string | null; onError: (text: string) => void; still?: boolean };

function View({ a, text, folder, onError, still }: ViewProps) {
  switch (a.kind) {
    case 'html':
      return <Frame id={a.id} html={text} folder={folder} onError={onError} still={still} />;
    case 'svg':
      // As an image, a drawing cannot run anything.
      return (
        <div className="artifact-pad drawing">
          <img src={`data:image/svg+xml;utf8,${encodeURIComponent(text.includes('xmlns=') ? text : text.replace('<svg', '<svg xmlns="http://www.w3.org/2000/svg"'))}`} alt={a.title} />
        </div>
      );
    case 'mermaid':
      return (
        <div className="artifact-pad">
          <Suspense fallback={<div className="genui-loading">Drawing…</div>}>
            <Mermaid code={text} />
          </Suspense>
        </div>
      );
    default:
      return (
        <div className="artifact-pad doc">
          <Markdown text={text} />
        </div>
      );
  }
}

export function ArtifactPanel({ chat }: { chat: Chat }) {
  const s = useStore();
  const all = s.artifacts(chat);
  const a = all.find((x) => x.id === s.artifactId) ?? all[all.length - 1];
  const [version, setVersion] = useState<number | null>(null);
  const [tab, setTab] = useState<'preview' | 'code'>('preview');
  const [file, setFile] = useState<{ key: string; text: string } | null>(null);
  const [error, setError] = useState('');
  const [run, setRun] = useState(0);
  const code = useRef<HTMLDivElement>(null);
  const full = a?.path ? fullPath(chat.project, a.path) : '';
  const fileKey = a?.path ? `${full}#${a.revision}#${run}` : '';

  useEffect(() => {
    setVersion(null);
    setTab('preview');
  }, [a?.id]);
  useEffect(() => {
    if (!fileKey) return;
    let live = true;
    void native.readText(full).then(
      (text) => live && setFile({ key: fileKey, text: text ?? '' }),
      (e) => live && setError(String(e)),
    );
    return () => {
      live = false;
    };
  }, [fileKey]);
  const at = version ?? (a ? a.versions.length - 1 : 0);
  const text = a?.path ? (file?.key.startsWith(`${full}#`) ? file.text : null) : (a?.versions[at] ?? '');
  useEffect(() => setError(''), [a?.id, text, run]);
  // Follow the writing.
  useEffect(() => {
    if (a?.open && code.current) code.current.scrollTop = code.current.scrollHeight;
  });

  if (!a) return <div className="empty-note">Pages, drawings, diagrams and documents the agent makes in this chat open here.</div>;
  const showCode = tab === 'code' || a.open;
  const lang = a.kind === 'mermaid' ? undefined : a.kind === 'markdown' ? 'markdown' : 'xml';

  const saveAs = async () => {
    const name = a.path ? a.title : `${slug(a.title)}.${EXTENSIONS[a.kind]}`;
    const path = await saveDialog({ defaultPath: name });
    if (!path) return;
    await native.writeText(path, text ?? '').then(
      () => s.toast(`Saved ${path}`, 'ok'),
      (e) => s.toast(String(e), 'error'),
    );
  };
  const openOutside = async () => {
    try {
      let path = full;
      if (!path) {
        path = joinPath(s.home, '.ramharness', 'artifacts', `${slug(a.title)}.${EXTENSIONS[a.kind]}`);
        await native.writeText(path, text ?? '');
      }
      await openPath(path);
    } catch (e) {
      s.toast(`Could not open it: ${e}`, 'error');
    }
  };

  return (
    <div className="artifact">
      <div className="artifact-bar">
        {all.length > 1 ? (
          <select className="select artifact-pick" aria-label="Artifact" value={a.id} onChange={(e) => s.showArtifact(chat, e.target.value)}>
            {all.map((x) => (
              <option key={x.id} value={x.id}>{x.title}</option>
            ))}
          </select>
        ) : (
          <span className="artifact-title" title={a.path ?? a.title}>{a.title}</span>
        )}
        {a.versions.length > 1 && !a.open && (
          <span className="versions">
            <button className="icon-btn sm" title="Older version" disabled={at === 0} onClick={() => setVersion(at - 1)}>
              <Icon.Chevron size={13} style={{ transform: 'rotate(180deg)' }} />
            </button>
            <span>v{at + 1} of {a.versions.length}</span>
            <button className="icon-btn sm" title="Newer version" disabled={at === a.versions.length - 1} onClick={() => setVersion(at + 1)}>
              <Icon.Chevron size={13} />
            </button>
          </span>
        )}
        {!a.open && (
          <div className="seg small" role="tablist">
            <button role="tab" aria-selected={tab === 'preview'} className={tab === 'preview' ? 'on' : ''} onClick={() => setTab('preview')}>Preview</button>
            <button role="tab" aria-selected={tab === 'code'} className={tab === 'code' ? 'on' : ''} onClick={() => setTab('code')}>Code</button>
          </div>
        )}
        {a.open && <span className="d">Writing…</span>}
        {(a.kind === 'html' || a.path) && !a.open && (
          <button className="icon-btn sm" title="Reload" onClick={() => setRun(run + 1)}><Icon.Retry size={14} /></button>
        )}
        <CopyButton text={text ?? ''} title="Copy the source" />
        <button className="icon-btn sm" title="Save as…" onClick={() => void saveAs()}><Icon.Download size={14} /></button>
        <button className="icon-btn sm" title={a.kind === 'html' || a.kind === 'svg' ? 'Open in your browser' : 'Open outside the app'} onClick={() => void openOutside()}><Icon.External size={14} /></button>
      </div>
      {error && !showCode && (
        <div className="artifact-error" role="alert">
          <span>{error}</span>
          <button
            className="btn sm"
            disabled={chat.busy}
            onClick={() => void s.send(chat, `"${a.title}"${a.path ? ` (${a.path})` : ''} shows an error in the preview: ${error}\nFind the cause and fix it.`)}
          >
            Ask to fix it
          </button>
        </div>
      )}
      <div className="artifact-body" ref={code}>
        {text === null ? (
          <div className="genui-loading">Reading…</div>
        ) : showCode ? (
          <pre className="artifact-code"><code className="hljs" dangerouslySetInnerHTML={{ __html: highlight(text, text.length < 120000 ? lang : undefined) }} /></pre>
        ) : (
          <View key={`${a.id}/${at}/${run}`} a={a} text={text} folder={full ? full.replace(/[\\/][^\\/]+$/, '') : null} onError={setError} />
        )}
      </div>
    </div>
  );
}

/** What the artifact looks like, small. Read once it scrolls into view. */
function Still({ e }: { e: LibraryEntry }) {
  const box = useRef<HTMLSpanElement>(null);
  const [text, setText] = useState('');
  const I = KIND_ICONS[e.kind];
  useEffect(() => {
    const seen = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) return;
      seen.disconnect();
      const read = e.file ? native.readText(e.file) : stills.get(libraryKey(e));
      void read.then((t) => setText(t && t.length < 400_000 ? t : ''), () => {});
    });
    seen.observe(box.current!);
    return () => seen.disconnect();
  }, [e.file, e.sessionId, e.id]);
  return (
    <span className={`still ${text ? e.kind : ''}`} ref={box} aria-hidden="true">
      {text ? (
        <span className="small">
          <View a={{ ...e, id: `still-${e.sessionId.slice(-8)}-${e.id}` }} text={text} folder={e.file ? e.file.replace(/[\\/][^\\/]+$/, '') : null} onError={() => {}} still />
        </span>
      ) : (
        <I size={26} />
      )}
    </span>
  );
}

/** Every artifact of every chat, newest first. */
export function Library() {
  const s = useStore();
  const [q, setQ] = useState('');
  const [kind, setKind] = useState<'' | ArtifactKind>('');
  const list = useMemo(
    () =>
      s.library
        .filter((e) => (!kind || e.kind === kind) && (!q || `${e.title} ${s.titleFor(e.sessionId) ?? ''}`.toLowerCase().includes(q.toLowerCase())))
        .sort((a, b) => b.at - a.at),
    [s.library, q, kind],
  );
  return (
    <div className="page-view">
      <div className="page-inner page">
        <h1>Library</h1>
        <p className="lead">Pages, drawings, diagrams and documents your chats made. Opening one opens its chat beside it.</p>
        {s.library.length > 0 && <div className="page-tools">
          <input className="input" placeholder="Search the library" value={q} onChange={(e) => setQ(e.target.value)} />
          <div className="seg small">
            <button className={!kind ? 'on' : ''} aria-pressed={!kind} onClick={() => setKind('')}>All</button>
            {(Object.keys(KIND_NAMES) as ArtifactKind[]).map((k) => (
              <button key={k} className={kind === k ? 'on' : ''} aria-pressed={kind === k} onClick={() => setKind(k)}>{KIND_NAMES[k]}s</button>
            ))}
          </div>
        </div>}
        {!list.length && (
          <div className="blank">
            <Icon.Library size={26} />
            <b>{s.library.length ? 'Nothing matches' : 'Nothing here yet'}</b>
            <span>{s.library.length ? 'Try another word or kind.' : 'Ask for a page, a diagram or a document and it is kept here.'}</span>
            {!s.library.length && <div className="starters">
              {LOOSE_STARTERS.map((f) => <button key={f.label} onClick={() => s.startChat(f.prompt)}><f.icon size={15} /> <span>{f.label}</span></button>)}
            </div>}
          </div>
        )}
        <div className="library-grid">
          {list.map((e) => {
            return (
              <div key={libraryKey(e)} className="library-item">
                <button className="open" onClick={() => void s.openArtifact(e)}>
                  <Still e={e} />
                  <b>{e.title}</b>
                  <span className="d">{KIND_NAMES[e.kind]} · {relativeDay(e.at)}</span>
                  <span className="d">{s.titleFor(e.sessionId) ?? 'A chat'}</span>
                </button>
                <button className="icon-btn sm remove" title="Remove from the library (the chat keeps it)" onClick={() => s.forgetArtifact(e)}>
                  <Icon.X size={13} />
                </button>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
