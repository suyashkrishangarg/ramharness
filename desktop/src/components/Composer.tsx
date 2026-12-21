import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog';
import { native } from '../lib/bridge';
import type { PermissionMode } from '../lib/settings';
import { type Attachment, type Chat, store } from '../lib/store';
import { EFFORTS, type Effort, modelName, settingsLabel } from '../lib/models';
import { ModelPicker } from './ModelPicker';
import { formatTokens, useDismiss } from './common';
import { MAX_FILE_CHARS, type TextFile, isText, withFiles } from '../lib/attach';
import * as Icon from './icons';

export const MODES: { id: PermissionMode; label: string; desc: string; icon: typeof Icon.Eye }[] = [
  { id: 'read-only', label: 'Read only', desc: 'Looks and answers; changes nothing', icon: Icon.Eye },
  { id: 'workspace-write', label: 'Edit project', desc: 'Changes files in this project; asks for the rest', icon: Icon.Pencil },
  { id: 'danger-full-access', label: 'Full access', desc: 'No limits outside the sandbox rules', icon: Icon.Zap },
  { id: 'default', label: 'Sandbox only', desc: 'The sandbox is the only boundary', icon: Icon.Shield },
];

interface Cmd {
  name: string;
  desc: string;
  local?: boolean;
}

const LOCAL: Cmd[] = [
  { name: 'clear', desc: 'Start a new chat', local: true },
  { name: 'model', desc: 'Switch the model', local: true },
  { name: 'effort', desc: 'How long the model thinks: off, low, medium, high, max or auto', local: true },
  { name: 'temperature', desc: 'How varied the replies are: 0 to 2, or auto', local: true },
  { name: 'plan', desc: 'Toggle plan mode', local: true },
  { name: 'mode', desc: 'Change what the agent may do', local: true },
  { name: 'cost', desc: 'Tokens used in this chat', local: true },
  { name: 'add-dir', desc: 'Let this chat use another folder', local: true },
  { name: 'export', desc: 'Save this chat as Markdown', local: true },
  { name: 'settings', desc: 'Open settings', local: true },
  { name: 'help', desc: 'Keys and commands', local: true },
  { name: 'compact', desc: 'Summarize the conversation to free context' },
];

const commandCache = new Map<string, Cmd[]>();
async function engineCommands(project: string): Promise<Cmd[]> {
  const hit = commandCache.get(project);
  if (hit) return hit;
  try {
    const res = await store.cliJson<{ commands: { name: string; description?: string }[] }>(['commands']);
    const list = res.commands.map((c) => ({ name: c.name, desc: c.description ?? '' }));
    commandCache.set(project, list);
    return list;
  } catch {
    return [];
  }
}

function fuzzy(hay: string, needle: string): number {
  if (!needle) return 1;
  const h = hay.toLowerCase();
  const n = needle.toLowerCase();
  const idx = h.indexOf(n);
  if (idx >= 0) return 1000 - idx - h.length * 0.01 + (h.endsWith(n) ? 50 : 0) + (h.lastIndexOf('/') < idx ? 100 : 0);
  let j = 0;
  for (let i = 0; i < h.length && j < n.length; i++) if (h[i] === n[j]) j++;
  return j === n.length ? 10 - h.length * 0.01 : -1;
}

export function exportMarkdown(chat: Chat): string {
  const lines: string[] = [`# ${store.chatTitle(chat) || 'Chat'}`, ''];
  for (const it of chat.transcript.items) {
    if (it.kind === 'user') lines.push(`## You`, '', it.text, '');
    else if (it.kind === 'assistant' && it.text) lines.push(`## ramharness`, '', it.text, '');
    else if (it.kind === 'tool') lines.push(`> ${it.tool} ${it.summary} (${it.status})`, '');
  }
  return lines.join('\n');
}

export function ContextRing({ used, max = 128000 }: { used: number; max?: number }) {
  const pct = Math.min(1, used / max);
  // Only worth a glance once the context starts filling up.
  if (pct < 0.5) return null;
  const r = 8;
  const c = 2 * Math.PI * r;
  return (
    <span className="ctx-ring" title={`Context: ${formatTokens(used)} of ${formatTokens(max)} tokens (${Math.round(pct * 100)}%)`}>
      <svg width="20" height="20" viewBox="0 0 20 20">
        <circle cx="10" cy="10" r={r} fill="none" stroke="var(--line-strong)" strokeWidth="2.2" />
        <circle
          cx="10" cy="10" r={r} fill="none" stroke={pct > 0.85 ? 'var(--del)' : 'var(--text)'} strokeWidth="2.2"
          strokeDasharray={`${c * pct} ${c}`} strokeLinecap="round" transform="rotate(-90 10 10)"
        />
      </svg>
    </span>
  );
}

export function ModeMenu({ chat, onClose, up = true }: { chat: Chat; onClose: () => void; up?: boolean }) {
  const ref = useDismiss<HTMLDivElement>(true, onClose);
  return (
    <div className={`pop ${up ? 'up' : 'down'}`} ref={ref} style={{ left: 0, width: 320 }}>
      <div className="pop-label">What the agent may do</div>
      {MODES.map((m) => (
        <button
          key={m.id}
          className="opt"
          onClick={() => {
            void store.setMode(chat, { mode: m.id });
            onClose();
          }}
        >
          <m.icon size={16} />
          <span className="main">
            <span>{m.label}</span>
            <span className="d">{m.desc}</span>
          </span>
          {chat.mode === m.id && <Icon.Check size={15} className="tick" />}
        </button>
      ))}
      <div className="menu-sep" />
      <button
        className="opt"
        onClick={() => {
          void store.setMode(chat, { plan: !chat.plan });
          onClose();
        }}
      >
        <Icon.Plan size={16} />
        <span className="main">
          <span>Plan first</span>
          <span className="d">Read and propose a plan; change nothing</span>
        </span>
        {chat.plan && <Icon.Check size={15} className="tick" />}
      </button>
    </div>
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

/** What can go with a message, behind one plus button. */
function AddMenu({ onFiles, onInsert, onFolder, onClose }: { onFiles: () => void; onInsert: (text: string) => void; onFolder: () => void; onClose: () => void }) {
  const ref = useDismiss<HTMLDivElement>(true, onClose);
  const row = (icon: typeof Icon.Plus, label: string, desc: string, run: () => void) => {
    const I = icon;
    return (
      <button className="opt" onClick={() => { onClose(); run(); }}>
        <I size={16} />
        <span className="main">
          <span>{label}</span>
          <span className="d">{desc}</span>
        </span>
      </button>
    );
  };
  return (
    <div className="pop up" ref={ref} style={{ left: 0, width: 340 }}>
      {row(Icon.Paperclip, 'Add files or images', 'From anywhere; you can also drop or paste them', onFiles)}
      {row(Icon.At, 'Mention a project file', 'Type @ and part of its name', () => onInsert('@'))}
      {row(Icon.Slash, 'Use a command or skill', 'Type / to see them all', () => onInsert('/'))}
      <div className="menu-sep" />
      {row(Icon.Folder, 'Add another folder', 'The agent may work there too, in this chat', onFolder)}
      {row(Icon.Plug, 'Connectors', 'Tools from other apps and services', () => store.openSettings('connectors'))}
    </div>
  );
}

export function Composer({ chat, hero, focusKey }: { chat: Chat; hero?: boolean; focusKey?: number }) {
  const [text, setText] = useState(chat.draft);
  const [images, setImages] = useState<Attachment[]>([]);
  const [attached, setAttached] = useState<TextFile[]>([]);
  const [menu, setMenu] = useState<null | 'model' | 'mode' | 'add'>(null);
  const [sel, setSel] = useState(0);
  const [cmds, setCmds] = useState<Cmd[]>(LOCAL);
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
  useEffect(() => {
    if (!chat.project) return;
    void engineCommands(chat.project).then((list) => {
      const names = new Set(LOCAL.map((c) => c.name));
      setCmds([...LOCAL, ...list.filter((c) => !names.has(c.name))]);
    });
  }, [chat.project]);
  useLayoutEffect(() => {
    const el = ta.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = Math.min(el.scrollHeight, 300) + 'px';
  }, [text]);

  // Slash commands while the first word is typed; @ mentions at the caret.
  const slash = /^\/(\S*)$/.exec(text);
  const before = text.slice(0, caret);
  const at = /(?:^|\s)@([^\s@]*)$/.exec(before);
  const files = store.files.get(chat.project) ?? [];
  const suggestions = useMemo(() => {
    if (slash) {
      return cmds
        .map((c) => ({ c, score: fuzzy(c.name, slash[1]) }))
        .filter((x) => x.score >= 0)
        .sort((a, b) => b.score - a.score)
        .slice(0, 12)
        .map((x) => ({ key: '/' + x.c.name, label: '/' + x.c.name, desc: x.c.desc }));
    }
    if (at) {
      return files
        .map((f) => ({ f, score: fuzzy(f.path, at[1]) }))
        .filter((x) => x.score >= 0)
        .sort((a, b) => b.score - a.score)
        .slice(0, 12)
        .map((x) => ({ key: x.f.path, label: x.f.path + (x.f.dir ? '/' : ''), desc: '' }));
    }
    return [];
  }, [slash?.[1], at?.[1], cmds, files]);
  const showSuggest = suggestions.length > 0 && !menu;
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
          const id = arg === 'auto' ? '' : (arg as Effort);
          if (arg && EFFORTS.some((e) => e.id === id)) {
            await store.setModelSettings(chat, { effort: id });
            store.toast(`Effort: ${EFFORTS.find((e) => e.id === id)!.label}`, 'ok');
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
        case 'plan':
          void store.setMode(chat, { plan: !chat.plan });
          return true;
        case 'mode': {
          const m = MODES.find((x) => x.id === arg || x.label.toLowerCase() === arg.toLowerCase());
          if (m) void store.setMode(chat, { mode: m.id });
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
        case 'export': {
          const path = await saveDialog({ defaultPath: 'chat.md', filters: [{ name: 'Markdown', extensions: ['md'] }] });
          if (path) {
            await native.writeText(path, exportMarkdown(chat));
            store.toast('Saved', 'ok');
          }
          return true;
        }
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
    if (m && LOCAL.some((c) => c.name === m[1] && c.local)) {
      setText('');
      await runLocal(m[1], m[2].trim());
      return;
    }
    const imgs = images;
    const message = withFiles(value, attached);
    setText('');
    setImages([]);
    setAttached([]);
    await store.send(chat, message, imgs);
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (showSuggest) {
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
    if (!found.length) return;
    e.preventDefault();
    const read = (await Promise.all(found.map(readImage))).filter(Boolean) as Attachment[];
    setImages((prev) => [...prev, ...read].slice(0, 20));
  };

  const addFiles = async (list: FileList | null) => {
    if (!list) return;
    for (const file of [...list]) {
      const image = await readImage(file);
      if (image) {
        setImages((prev) => [...prev, image].slice(0, 20));
        continue;
      }
      const text = file.size <= MAX_FILE_CHARS * 4 ? await file.text().catch(() => '\0') : '';
      if (!text && file.size > 0) store.toast(`${file.name} is too long to attach. Put it in the project and mention it with @.`, 'error');
      else if (!isText(text)) store.toast(`${file.name} is not text or an image. Put it in the project and ask about it there.`, 'error');
      else if (text.length > MAX_FILE_CHARS) store.toast(`${file.name} is too long to attach. Put it in the project and mention it with @.`, 'error');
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

  const modeInfo = MODES.find((m) => m.id === chat.mode) ?? MODES[1];
  const route = chat.model || store.defaultRoute;
  const tuned = settingsLabel(chat.effort, chat.temperature);
  const canSend = !!text.trim() || images.length > 0 || attached.length > 0;
  const placeholder = chat.busy
    ? 'Add to what it is doing… (Enter steers, Esc stops)'
    : !chat.project
      ? 'Open a project to start'
      : chat.plan
        ? 'Describe what to plan…'
        : 'Ask, or tell it what to build…';

  return (
    <div className={`composer-wrap ${hero ? 'hero-mode' : ''}`}>
      {chat.queue.length > 0 && (
        <div className="queue">
          {chat.queue.map((q, i) => (
            <div key={i}>
              <Icon.Chevron size={14} /> Next: {q.text}
            </div>
          ))}
        </div>
      )}
      <div
        className={`composer ${chat.plan ? 'plan' : ''} ${drag ? 'drag' : ''}`}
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
        {showSuggest && (
          <div className="pop up" style={{ left: 8, right: 8 }}>
            <div className="pop-label">{slash ? 'Commands' : 'Files'}</div>
            {suggestions.map((sug, i) => (
              <button
                key={sug.key}
                className={`opt ${i === sel ? 'sel' : ''}`}
                onMouseEnter={() => setSel(i)}
                onMouseDown={(e) => {
                  e.preventDefault();
                  accept(i);
                }}
              >
                {slash ? <Icon.Slash size={15} /> : sug.label.endsWith('/') ? <Icon.Folder size={15} /> : <Icon.File size={15} />}
                <span className="main">
                  <span style={{ fontFamily: slash ? undefined : 'var(--mono)', fontSize: slash ? undefined : 12.5 }}>{sug.label}</span>
                  {sug.desc && <span className="d">{sug.desc}</span>}
                </span>
              </button>
            ))}
          </div>
        )}
        {(images.length > 0 || attached.length > 0) && (
          <div className="attachments">
            {attached.map((f) => (
              <div key={f.name} className="attach file-chip">
                <Icon.File size={15} />
                <span>{f.name}</span>
                <button title="Remove" onClick={() => setAttached(attached.filter((x) => x !== f))}>
                  <Icon.X size={12} />
                </button>
              </div>
            ))}
            {images.map((im, i) => (
              <div key={i} className="attach">
                <img src={im.dataUrl} alt={im.name} />
                <button title="Remove" onClick={() => setImages(images.filter((_, j) => j !== i))}>
                  <Icon.X size={12} />
                </button>
              </div>
            ))}
          </div>
        )}
        <textarea
          ref={ta}
          rows={1}
          value={text}
          placeholder={placeholder}
          disabled={!chat.project}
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
          <div style={{ position: 'relative' }}>
            <button className={`icon-btn ${menu === 'add' ? 'on' : ''}`} title="Add files, folders and more" aria-haspopup="menu" aria-expanded={menu === 'add'} disabled={!chat.project} onClick={() => setMenu(menu === 'add' ? null : 'add')}>
              <Icon.Plus size={18} />
            </button>
            {menu === 'add' && <AddMenu onFiles={() => fileInput.current?.click()} onInsert={insert} onFolder={() => void addFolder()} onClose={() => setMenu(null)} />}
          </div>
          <div className="mode-wrap" style={{ position: 'relative' }}>
            <button className={`chip-btn ${chat.plan ? 'on' : ''}`} onClick={() => setMenu(menu === 'mode' ? null : 'mode')} title="What the agent may do (Shift+Tab: plan)">
              {chat.plan ? <Icon.Plan size={15} /> : <modeInfo.icon size={15} />}
              <span>{chat.plan ? `Plan · ${modeInfo.label}` : modeInfo.label}</span>
              <Icon.ChevronDown size={13} />
            </button>
            {menu === 'mode' && <ModeMenu chat={chat} onClose={() => setMenu(null)} />}
          </div>
          <div className="grow" />
          {chat.transcript.contextTokens > 0 && <ContextRing used={chat.transcript.contextTokens} max={store.contextWindow(route)} />}
          <div style={{ position: 'relative' }}>
            <button className="chip-btn model-chip" onClick={() => setMenu(menu === 'model' ? null : 'model')} title={`${route}: model, effort and temperature`} aria-haspopup="dialog" aria-expanded={menu === 'model'}>
              <span className="name">{modelName(route)}</span>
              {tuned && <span className="tuned">{tuned}</span>}
              <Icon.ChevronDown size={13} />
            </button>
            {menu === 'model' && (
              <ModelPicker chat={chat} current={route} onPick={(r) => void store.setModel(chat, r)} onClose={() => setMenu(null)} />
            )}
          </div>
          {chat.busy && !canSend ? (
            <button className="send" title="Stop (Esc)" onClick={() => void store.cancel(chat)}>
              <Icon.Stop size={16} />
            </button>
          ) : (
            <button className="send" title={chat.busy ? 'Steer the running turn' : 'Send'} disabled={!canSend || !chat.project} onClick={() => void submit()}>
              <Icon.ArrowUp size={17} />
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
