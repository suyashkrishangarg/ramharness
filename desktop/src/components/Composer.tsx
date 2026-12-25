// The message box, and under it what the next message runs with: folder, permissions, model.

import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { WINDOWS } from '../lib/platform';
import { native } from '../lib/bridge';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { MAX_FILE_CHARS, type TextFile, isLongPaste, isText, keptAt, withFiles, withNotes } from '../lib/attach';
import { commandsFor, knownCommands, isLocal, rank } from '../lib/commands';
import { EFFORTS, effortLabel, modelName, typed } from '../lib/models';
import type { PermissionMode } from '../lib/settings';
import { type Attachment, type Chat, store } from '../lib/store';
import { Menu, type MenuEntry } from './Menu';
import { ModelPicker } from './ModelPicker';
import { exportChat, projectEntries } from './chat-actions';
import { formatDuration, formatTokens } from './common';
import * as Icon from './icons';

export const MODES: { id: PermissionMode; label: string; desc: string; icon: typeof Icon.Eye }[] = [
  { id: 'read-only', label: 'Read only', desc: 'Looks around and answers. Changes nothing.', icon: Icon.Eye },
  { id: 'workspace-write', label: 'Edit files', desc: 'Changes files in this folder, and asks before commands.', icon: Icon.Pencil },
  { id: 'danger-full-access', label: 'Full access', desc: 'Anything on this computer, without asking. No sandbox.', icon: Icon.Zap },
  { id: 'default', label: 'Sandbox only', desc: 'Never asks. The sandbox keeps it in this folder.', icon: Icon.Shield },
];

/** The engine's own output styles; a folder's or a plugin's are chosen in Settings. */
const STYLES = [
  ['default', 'Normal', 'Does the task and replies briefly'],
  ['explanatory', 'Explain', 'Says why, and how the code works'],
  ['learning', 'Teach', 'Leaves small parts for you to write'],
] as const;

function modeEntries(chat: Chat): MenuEntry[] {
  return [
    { heading: 'What the agent may do' },
    ...MODES.map((m) => ({ label: m.label, desc: m.desc, icon: m.icon, on: !chat.plan && chat.mode === m.id, run: () => void store.setMode(chat, { mode: m.id, plan: false }) })),
    'line',
    { label: 'Plan first', desc: 'Proposes a plan and waits for your yes.', icon: Icon.Plan, kbd: 'Shift Tab', on: chat.plan, run: () => void store.setMode(chat, { plan: !chat.plan }) },
  ];
}

/** How full the model's context is. Shown once it starts to matter; a click makes room. */
function ContextRing({ chat, max }: { chat: Chat; max: number }) {
  const used = chat.transcript.contextTokens;
  const part = Math.min(1, used / max);
  if (part < 0.4) return null;
  const r = 6;
  const c = 2 * Math.PI * r;
  return (
    <button
      className="chip-btn"
      disabled={chat.busy}
      title={`Context: ${formatTokens(used)} of ${formatTokens(max)} tokens. Click to summarize the chat and make room.`}
      onClick={() => void store.send(chat, '/compact')}
    >
      <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
        <circle cx="8" cy="8" r={r} fill="none" stroke="var(--line-strong)" strokeWidth="2" />
        <circle cx="8" cy="8" r={r} fill="none" stroke={part > 0.85 ? 'var(--del)' : 'currentColor'} strokeWidth="2" strokeDasharray={`${c * part} ${c}`} transform="rotate(-90 8 8)" />
      </svg>
      {Math.round(part * 100)}%
    </button>
  );
}

function readImage(file: File): Promise<Attachment | null> {
  return new Promise((resolve) => {
    if (!/^image\/(png|jpeg|gif|webp)$/.test(file.type)) return resolve(null);
    const r = new FileReader();
    r.onload = () => resolve({ name: file.name || 'image', dataUrl: String(r.result) });
    r.onerror = () => resolve(null);
    r.readAsDataURL(file);
  });
}

/** One picture of a screen or window the user picks. */
async function takeScreenshot(): Promise<Attachment> {
  const stream = await navigator.mediaDevices.getDisplayMedia({ video: true });
  try {
    const video = document.createElement('video');
    video.srcObject = stream;
    await video.play();
    // The first frames can still show the window the choice was made in.
    await new Promise((done) => setTimeout(done, 400));
    const canvas = document.createElement('canvas');
    canvas.width = video.videoWidth;
    canvas.height = video.videoHeight;
    canvas.getContext('2d')!.drawImage(video, 0, 0);
    return { name: 'screenshot', dataUrl: canvas.toDataURL('image/png') };
  } finally {
    stream.getTracks().forEach((t) => t.stop());
  }
}

export function Composer({ chat, hero, focusKey }: { chat: Chat; hero?: boolean; focusKey?: number }) {
  const [text, setText] = useState(chat.draft);
  const [images, setImages] = useState<Attachment[]>([]);
  const [attached, setAttached] = useState<TextFile[]>([]);
  const [menu, setMenu] = useState<null | 'model' | 'mode'>(null);
  const [sel, setSel] = useState(0);
  const [cmds, setCmds] = useState(() => knownCommands(chat.project));
  const [caret, setCaret] = useState(0);
  const [drag, setDrag] = useState(false);
  const ta = useRef<HTMLTextAreaElement>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const s = store.settings;

  useEffect(() => {
    setImages([]);
    setAttached([]);
  }, [chat.key]);
  // A new chat, or a parent that filled `chat.draft` (a starter, "edit")
  // and bumped `focusKey`: load the draft and focus the box, without
  // remounting, so attached images and menus are kept.
  useEffect(() => {
    setText(chat.draft);
    const el = ta.current;
    if (el) {
      el.focus();
      el.setSelectionRange(chat.draft.length, chat.draft.length);
    }
  }, [chat.key, focusKey]);
  useEffect(() => {
    if (!chat.attach) return;
    const file = chat.attach;
    chat.attach = null;
    setAttached((prev) => [...prev.filter((f) => f.name !== file.name), file]);
    ta.current?.focus();
  });
  useEffect(() => {
    chat.draft = text;
  }, [text, chat]);
  // Typing anywhere that is not a field goes to the message box.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      if (!t || t.closest('input, textarea, select, [contenteditable], .modal')) return;
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      if (e.key.length === 1 || e.key === 'Enter') {
        if (e.key === 'Enter' && t.tagName === 'BUTTON') return;
        ta.current?.focus();
      }
    };
    const onFocus = () => {
      if (document.activeElement === document.body) ta.current?.focus();
    };
    window.addEventListener('keydown', onKey);
    window.addEventListener('focus', onFocus);
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('focus', onFocus);
    };
  }, []);
  useLayoutEffect(() => {
    const el = ta.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = Math.min(el.scrollHeight, 300) + 'px';
  }, [text]);

  // Slash commands while the first word is typed; @ mentions at the caret.
  const slash = /^\/(\S*)$/.exec(text);
  useEffect(() => {
    setCmds(knownCommands(chat.project));
    if (!chat.project) return;
    let live = true;
    void commandsFor(chat.project).then((list) => live && setCmds(list));
    return () => { live = false; };
  }, [chat.project, !!slash]);
  const before = text.slice(0, caret);
  const at = /(?:^|\s)@([^\s@]*)$/.exec(before);
  const files = store.files.get(chat.project) ?? [];
  const suggestions = useMemo(() => {
    if (slash) return rank(cmds, slash[1], (c) => c.name, 200).map((c) => ({ key: `/${c.name}`, label: `/${c.name}`, desc: c.desc, group: slash[1] ? '' : c.group }));
    if (at) return rank(files, at[1], (f) => f.path).map((f) => ({ key: f.path, label: f.path + (f.dir ? '/' : ''), desc: '', group: '' }));
    return [];
  }, [slash?.[1], at?.[1], cmds, files]);
  useEffect(() => setSel(0), [suggestions.length, slash?.[1], at?.[1]]);

  const accept = (i: number) => {
    const sug = suggestions[i];
    if (!sug) return;
    if (slash) {
      setText(sug.key + ' ');
    } else if (at) {
      const start = caret - at[1].length;
      const next = text.slice(0, start) + sug.key + ' ' + text.slice(caret);
      setText(next);
      const pos = start + sug.key.length + 1;
      requestAnimationFrame(() => {
        ta.current?.setSelectionRange(pos, pos);
        setCaret(pos);
      });
    }
    ta.current?.focus();
  };

  const runLocal = useCallback(
    async (cmd: string, arg: string): Promise<boolean> => {
      switch (cmd) {
        case 'clear':
          store.newChat();
          return true;
        case 'model':
          if (arg) void store.setModel(chat, arg);
          else setMenu('model');
          return true;
        case 'effort': {
          const id = arg === 'auto' ? '' : arg;
          if (arg && EFFORTS[id]) {
            await store.setModelSettings(chat, { effort: id });
            store.toast(`Effort: ${EFFORTS[id].label}`, 'ok');
          } else setMenu('model');
          return true;
        }
        case 'temperature': {
          const n = Number(arg);
          if (arg === 'auto') await store.setModelSettings(chat, { temperature: null });
          else if (arg && n >= 0 && n <= 2) await store.setModelSettings(chat, { temperature: n });
          else setMenu('model');
          return true;
        }
        case 'set': {
          const [, name, value] = /^(\S+)\s+([\s\S]+)$/.exec(arg) ?? [];
          if (name) await store.setModelSettings(chat, { [name]: value === 'auto' ? null : typed(value) });
          else setMenu('model');
          return true;
        }
        case 'plan':
          void store.setMode(chat, { plan: !chat.plan });
          return true;
        case 'mode': {
          const m = MODES.find((x) => x.id === arg || x.label.toLowerCase() === arg.toLowerCase());
          if (m) void store.setMode(chat, { mode: m.id, plan: false });
          else setMenu('mode');
          return true;
        }
        case 'cost':
          store.toast(`This chat: ${formatTokens(chat.transcript.totalTokens)} tokens · context ${formatTokens(chat.transcript.contextTokens)}`);
          return true;
        case 'add-dir': {
          const dir = arg || ((await openDialog({ directory: true, title: 'Add a folder to this chat' })) as string | null);
          if (dir) void store.addDir(chat, dir);
          return true;
        }
        case 'btw':
          await store.askAside(chat, arg);
          return true;
        case 'export':
          await exportChat(chat);
          return true;
        case 'settings':
          store.openSettings('general');
          return true;
        case 'help':
          store.openSettings('shortcuts');
          return true;
        default:
          return false;
      }
    },
    [chat],
  );

  const submit = async () => {
    const value = text.trim();
    if (!canSend) return;
    const m = /^\/(\S+)\s*([\s\S]*)$/.exec(value);
    if (m && isLocal(m[1])) {
      setText('');
      await runLocal(m[1], m[2].trim());
      return;
    }
    if (!store.hasModel(chat)) return;
    const imgs = images;
    const message = withFiles(withNotes(value, chat.notes), attached);
    chat.notes = [];
    setText('');
    setImages([]);
    setAttached([]);
    await store.send(chat, message, imgs);
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (suggestions.length > 0 && !menu) {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        setSel((sel + 1) % suggestions.length);
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        setSel((sel - 1 + suggestions.length) % suggestions.length);
        return;
      }
      if (e.key === 'Tab' || (e.key === 'Enter' && !e.shiftKey && (at || (slash && suggestions[sel]?.key !== '/' + slash[1])))) {
        e.preventDefault();
        accept(sel);
        return;
      }
    }
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === 'u') {
      e.preventDefault();
      fileInput.current?.click();
      return;
    }
    if (e.key === 'Tab' && e.shiftKey) {
      e.preventDefault();
      void store.setMode(chat, { plan: !chat.plan });
      return;
    }
    if (e.key === 'Escape' && chat.busy) {
      e.preventDefault();
      void store.cancel(chat);
      return;
    }
    if (e.key === 'ArrowUp' && !text) {
      const last = [...chat.transcript.items].reverse().find((i) => i.kind === 'user');
      if (last && last.kind === 'user') {
        e.preventDefault();
        setText(last.text);
      }
      return;
    }
    if (e.key === 'Enter') {
      const wantsSend = s.sendKey === 'enter' ? !e.shiftKey && !e.ctrlKey : e.ctrlKey || e.metaKey;
      if (wantsSend) {
        e.preventDefault();
        void submit();
      }
    }
  };

  const onPaste = async (e: React.ClipboardEvent) => {
    const found: File[] = [];
    for (const item of e.clipboardData.items) {
      if (item.kind === 'file') {
        const f = item.getAsFile();
        if (f) found.push(f);
      }
    }
    if (found.length) {
      e.preventDefault();
      void addFiles(found);
      return;
    }
    const pasted = e.clipboardData.getData('text/plain');
    if (!isLongPaste(pasted) || pasted.length > MAX_FILE_CHARS) return;
    e.preventDefault();
    setAttached((prev) => {
      const n = prev.filter((f) => f.name.startsWith('Pasted text')).length;
      return [...prev, { name: `Pasted text${n ? ` ${n + 1}` : ''}`, text: pasted }];
    });
  };

  /** For what the message cannot carry: a PDF, a spreadsheet, a very long text. */
  const keepFile = async (file: File) => {
    if (file.size > 100 * 1024 * 1024) return store.toast(`${file.name} is larger than 100 MB. Mention it with @ from its folder instead.`, 'error');
    if (chat.worktree) return store.toast(`The new worktree does not exist yet. Send a message first, then add ${file.name}.`, 'error');
    try {
      const path = await native.keepFile(chat.project, file.name, await file.arrayBuffer());
      setAttached((prev) => [...prev.filter((f) => f.name !== file.name), { name: file.name, text: keptAt(path) }].slice(0, 10));
    } catch (e) {
      store.toast(`Could not add ${file.name}: ${e}`, 'error');
    }
  };

  const addFiles = async (list: Iterable<File> | null) => {
    if (!list) return;
    for (const file of [...list]) {
      const image = await readImage(file);
      if (image) {
        setImages((prev) => [...prev, image].slice(0, 20));
        continue;
      }
      const text = file.size <= MAX_FILE_CHARS * 4 ? await file.text().catch(() => null) : null;
      if (text === null || text.length > MAX_FILE_CHARS || !isText(text)) await keepFile(file);
      else setAttached((prev) => [...prev.filter((f) => f.name !== file.name), { name: file.name, text }].slice(0, 10));
    }
  };
  const insert = (what: string) => {
    // A command starts a message; anything else goes at its end.
    const next = what === '/' ? `/${text && ` ${text}`}` : `${text}${text && !/\s$/.test(text) ? ' ' : ''}${what}`;
    const at = what === '/' ? 1 : next.length;
    setText(next);
    setCaret(at);
    requestAnimationFrame(() => {
      ta.current?.focus();
      ta.current?.setSelectionRange(at, at);
    });
  };
  const addFolder = async () => {
    const dir = await openDialog({ directory: true, title: 'Add a folder to this chat' });
    if (typeof dir === 'string') void store.addDir(chat, dir);
  };

  const addEntries = (): (MenuEntry | false)[] => [
    { label: 'Add files or images', icon: Icon.Paperclip, kbd: 'Ctrl+U', run: () => fileInput.current?.click() },
    !!navigator.mediaDevices?.getDisplayMedia && {
      label: 'Take a screenshot',
      icon: Icon.Camera,
      run: () => void takeScreenshot().then(
        (shot) => setImages((prev) => [...prev, shot].slice(0, 20)),
        (e: Error) => e.name !== 'NotAllowedError' && store.toast(`No screenshot: ${e.message}`, 'error'),
      ),
    },
    { label: 'Mention a file', icon: Icon.At, kbd: '@', run: () => insert('@') },
    { label: 'Commands and skills', icon: Icon.Slash, kbd: '/', run: () => insert('/') },
    'line',
    { label: 'Research a topic', icon: Icon.Search, run: () => { if (!s.allowNetwork) store.update({ allowNetwork: true }); setText((t) => `/research ${t}`); ta.current?.focus(); } },
    { label: 'Let commands use the internet', icon: Icon.Globe, on: s.allowNetwork, run: () => store.update({ allowNetwork: !s.allowNetwork }) },
    {
      label: 'More',
      icon: Icon.Dots,
      sub: () => [
        { label: 'Let it use another folder…', icon: Icon.Folder, run: () => void addFolder() },
        { label: 'Instructions for this folder', icon: Icon.Book, run: () => store.openSettings('memory') },
        { label: 'Connectors', icon: Icon.Plug, run: () => store.openSettings('connectors') },
        'line',
        { heading: 'Reply style' },
        ...STYLES.map(([id, label, desc]) => ({ label, desc, on: (s.outputStyle || 'default') === id, run: () => store.update({ outputStyle: id === 'default' ? '' : id }) })),
      ],
    },
  ];

  const mode = MODES.find((m) => m.id === chat.mode) ?? MODES[1];
  const ModeIcon = chat.plan ? Icon.Plan : mode.icon;
  const route = chat.model || store.defaultRoute;
  const effort = store.modelInfo(route)?.reasoning === false || chat.transcript.ignored.includes('effort') ? '' : effortLabel(chat.modelSettings);
  const canSend = !!text.trim() || images.length > 0 || attached.length > 0 || chat.notes.length > 0;
  const project = store.projects.find((p) => p.path === chat.project);
  const placeholder = chat.busy ? 'Add to what it is doing…' : chat.plan ? 'Describe what to plan…' : chat.temporary && hero ? 'Ask something you do not want to keep' : hero ? 'What should we work on?' : 'Reply…';

  return (
    <div className="composer-wrap">
      {chat.jobs.map((j) => (
        <div key={j.id} className="queued job">
          <span className="d">Running</span> <span title={j.summary}>{j.summary || j.id}</span>
          <span className="d">{formatDuration(j.seconds * 1000)}</span>
          <button className="btn sm" aria-label={`Stop ${j.summary || j.id}`} onClick={() => void store.loadJobs(chat, j.id)}>Stop</button>
        </div>
      ))}
      {chat.queue.map((q, i) => (
        <div key={i} className="queued"><span className="d">Next</span> <span>{q.text}</span></div>
      ))}
      <div
        className={`composer ${drag ? 'drag' : ''}`}
        onClick={(e) => e.target === e.currentTarget && ta.current?.focus()}
        onDragOver={(e) => {
          e.preventDefault();
          setDrag(true);
        }}
        onDragLeave={() => setDrag(false)}
        onDrop={(e) => {
          e.preventDefault();
          setDrag(false);
          void addFiles(e.dataTransfer.files);
        }}
      >
        {suggestions.length > 0 && !menu && (
          <div className="suggest" role="listbox" aria-label={slash ? 'Commands' : 'Files'}>
            {suggestions.map((sug, i) => (
              <Fragment key={sug.key}>
              {sug.group && sug.group !== suggestions[i - 1]?.group && <div className="group" role="presentation">{sug.group}</div>}
              <button
                role="option"
                aria-selected={i === sel}
                className={`opt ${i === sel ? 'sel' : ''}`}
                ref={(el) => { if (i === sel) el?.scrollIntoView({ block: 'nearest' }); }}
                onMouseMove={() => setSel(i)}
                onMouseDown={(e) => {
                  e.preventDefault();
                  accept(i);
                }}
              >
                {!slash && (sug.label.endsWith('/') ? <Icon.Folder size={15} /> : <Icon.File size={15} />)}
                <span className={slash ? 'cmd' : 'path'}>{sug.label}</span>
                {sug.desc && <span className="d">{sug.desc}</span>}
              </button>
              </Fragment>
            ))}
          </div>
        )}
        {(images.length > 0 || attached.length > 0 || chat.notes.length > 0) && (
          <div className="attachments">
            {chat.notes.length > 0 && (
              <div className="attach file-chip">
                <Icon.Comment size={15} />
                <span>{chat.notes.length === 1 ? '1 comment' : `${chat.notes.length} comments`}</span>
                <button title="Remove the comments" onClick={() => { chat.notes = []; store.emit(); }}><Icon.X size={12} /></button>
              </div>
            )}
            {attached.map((f) => (
              <div key={f.name} className="attach file-chip">
                <Icon.File size={15} />
                <span>{f.name}</span>
                <button title={`Remove ${f.name}`} onClick={() => setAttached(attached.filter((x) => x !== f))}><Icon.X size={12} /></button>
              </div>
            ))}
            {images.map((im, i) => (
              <div key={i} className="attach">
                <img src={im.dataUrl} alt={im.name} />
                <button title={`Remove ${im.name}`} onClick={() => setImages(images.filter((_, j) => j !== i))}><Icon.X size={12} /></button>
              </div>
            ))}
          </div>
        )}
        <textarea
          ref={ta}
          rows={hero ? 2 : 1}
          value={text}
          placeholder={placeholder}
          onChange={(e) => {
            setText(e.target.value);
            setCaret(e.target.selectionStart);
          }}
          onSelect={(e) => setCaret((e.target as HTMLTextAreaElement).selectionStart)}
          onKeyDown={onKeyDown}
          onPaste={onPaste}
          aria-label="Message"
        />
        <div className="composer-bar">
          <input ref={fileInput} type="file" multiple hidden onChange={(e) => { void addFiles(e.target.files).then(() => { if (fileInput.current) fileInput.current.value = ''; }); }} />
          <Menu title="Add files, folders and more" side={hero ? 'down' : 'up'} width={250} items={addEntries}><Icon.Plus size={18} /></Menu>
          {hero && (
            <Menu className="chip-btn" title="The folder to work in" width={320} search={store.projects.length > 6 ? 'Find a folder' : undefined} items={() => projectEntries(chat)}>
              <Icon.Folder size={15} />
              <span>{project?.name ?? 'No folder'}{chat.worktree && ', new worktree'}</span>
              <Icon.ChevronDown size={13} />
            </Menu>
          )}
          <Menu className={`chip-btn ${chat.plan ? 'on' : ''}`} title="What the agent may do" side={hero ? 'down' : 'up'} width={370} items={() => modeEntries(chat)} open={menu === 'mode'} onOpen={(open) => setMenu(open ? 'mode' : null)}>
            <ModeIcon size={15} />
            <span>{chat.plan ? 'Plan first' : mode.label}</span>
            <Icon.ChevronDown size={13} />
          </Menu>
          <span className="grow" />
          <ContextRing chat={chat} max={store.contextWindow(route)} />
          <ModelPicker className="chip-btn" chat={chat} current={route} side={hero ? 'down' : 'up'} align="end" onPick={(r) => void store.setModel(chat, r)} open={menu === 'model'} onOpen={(open) => setMenu(open ? 'model' : null)}>
            <span className="name">{modelName(route)}</span>
            {effort && <span className="tuned">{effort}</span>}
            <Icon.ChevronDown size={13} />
          </ModelPicker>
          {WINDOWS && (
            <button
              className="icon-btn"
              title="Dictate (Win+H)"
              onClick={() => {
                ta.current?.focus();
                native.dictate().catch((e) => store.toast(String(e), 'error'));
              }}
            >
              <Icon.Mic size={17} />
            </button>
          )}
          {chat.busy && !canSend ? (
            <button className="send stop" title="Stop (Esc)" onClick={() => void store.cancel(chat)}><Icon.Stop size={16} /></button>
          ) : (
            <button className="send" title={chat.busy ? 'Send now: it reads this at its next step' : 'Send'} disabled={!canSend} onClick={() => void submit()}><Icon.ArrowUp size={17} /></button>
          )}
        </div>
      </div>
    </div>
  );
}
