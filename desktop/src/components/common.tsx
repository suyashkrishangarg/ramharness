import { Fragment, memo, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import type { LineNote } from '../lib/attach';
import { renderBlocks } from '../lib/markdown';
import { mathVersion, onMath } from '../lib/math';
import { diffLines, type ToolChange } from '../lib/transcript';
import * as Icon from './icons';

/** Closes on an outside click or Escape. */
export function useDismiss<T extends HTMLElement>(open: boolean, close: () => void) {
  const ref = useRef<T>(null);
  useEffect(() => {
    if (!open) return;
    // A question on top is answered first.
    const asking = () => !!document.querySelector('dialog[open], .menu');
    const onDown = (e: MouseEvent) => {
      if (asking()) return;
      if (ref.current && !ref.current.contains(e.target as Node)) close();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !asking()) {
        e.stopPropagation();
        close();
      }
    };
    document.addEventListener('mousedown', onDown);
    document.addEventListener('keydown', onKey, true);
    return () => {
      document.removeEventListener('mousedown', onDown);
      document.removeEventListener('keydown', onKey, true);
    };
  }, [open, close]);
  // A popup opening up or down gets at most the room between its anchor and
  // the window edge, and scrolls inside it.
  useLayoutEffect(() => {
    const el = ref.current;
    const anchor = el?.parentElement;
    if (!open || !el || !anchor || !el.classList.contains('pop')) return;
    const box = anchor.getBoundingClientRect();
    // The scroller that holds the popup cuts it off too, not only the window.
    let clip = anchor.parentElement;
    while (clip && !/(auto|scroll|hidden)/.test(getComputedStyle(clip).overflowY)) clip = clip.parentElement;
    const view = clip?.getBoundingClientRect() ?? { top: 0, bottom: window.innerHeight };
    const room = el.classList.contains('up') ? box.top - Math.max(0, view.top) - 14 : Math.min(window.innerHeight, view.bottom) - box.bottom - 12;
    el.style.maxHeight = `${Math.max(160, Math.floor(room))}px`;
    el.style.overflowY = 'auto';
  }, [open]);
  return ref;
}

export async function copyText(text: string): Promise<void> {
  await navigator.clipboard.writeText(text);
}

export const Markdown = memo(function Markdown({ text, streaming }: { text: string; streaming?: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  const math = useSyncExternalStore(onMath, mathVersion);
  const blocks = useMemo(() => renderBlocks(text, streaming), [text, streaming, math]);
  const onClick = (e: React.MouseEvent) => {
    const el = e.target as HTMLElement;
    const copy = el.closest('[data-copy]');
    if (copy) {
      const code = copy.closest('.code')?.querySelector('code')?.textContent ?? '';
      void copyText(code);
      copy.textContent = 'Copied';
      setTimeout(() => (copy.textContent = 'Copy'), 1400);
      return;
    }
    const link = el.closest('a[data-external]') as HTMLAnchorElement | null;
    if (link) {
      e.preventDefault();
      const href = link.getAttribute('href') ?? '';
      if (/^https?:|^mailto:/.test(href)) void openUrl(href);
    }
  };
  return (
    <div className="prose" ref={ref} onClick={onClick}>
      <div>
        {blocks.map((html, i) => <div key={i} className="md-block" dangerouslySetInnerHTML={{ __html: html }} />)}
      </div>
      {streaming && <span className="cursor" />}
    </div>
  );
});

export function CopyButton({ text, title = 'Copy' }: { text: string; title?: string }) {
  const [done, setDone] = useState(false);
  return (
    <button
      className="icon-btn sm"
      title={title}
      onClick={() => {
        void copyText(text);
        setDone(true);
        setTimeout(() => setDone(false), 1200);
      }}
    >
      {done ? <Icon.Check size={14} /> : <Icon.Copy size={14} />}
    </button>
  );
}

/** `notes` lets the user comment on a line; the comments are kept by the caller. */
export interface DiffNotes {
  list: LineNote[];
  add: (line: string, text: string) => void;
  remove: (note: LineNote) => void;
}

function NoteBox({ onSave, onClose }: { onSave: (text: string) => void; onClose: () => void }) {
  const [text, setText] = useState('');
  const save = () => {
    if (text.trim()) onSave(text.trim());
    onClose();
  };
  return (
    <form className="line-note" onSubmit={(e) => { e.preventDefault(); save(); }}>
      <textarea
        autoFocus
        rows={2}
        value={text}
        aria-label="Comment on this line"
        placeholder="What should change here?"
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Escape') { e.stopPropagation(); onClose(); }
          if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); save(); }
        }}
      />
      <div>
        <button type="button" className="btn sm ghost" onClick={onClose}>Cancel</button>
        <button className="btn sm primary" disabled={!text.trim()}>Comment</button>
      </div>
    </form>
  );
}

export function DiffView({ change, notes }: { change: ToolChange; notes?: DiffNotes }) {
  const lines = diffLines(change);
  const [at, setAt] = useState<number | null>(null);
  const shown = lines.slice(0, 600);
  return (
    <div className="diff">
      {shown.map((l, i) =>
        l.type === 'hunk' ? (
          <div key={i} className="ln hunk">{l.text}</div>
        ) : l.type === 'file' ? (
          <div key={i} className="ln file">{l.text}</div>
        ) : (
          <Fragment key={i}>
            <div className={`ln ${l.type}`}>
              <span className="g">{l.type === 'add' ? '+' : l.type === 'del' ? '−' : ' '}</span>
              <span>{l.text || ' '}</span>
              {notes && l.text.trim() && (
                <button className="add-note" title="Comment on this line" onClick={() => setAt(i)}><Icon.Comment size={13} /></button>
              )}
            </div>
            {at === i && notes && <NoteBox onSave={(text) => notes.add(l.text, text)} onClose={() => setAt(null)} />}
            {notes?.list.filter((n) => n.line === l.text).map((n, k) => (
              <div key={k} className="line-note kept">
                <span>{n.text}</span>
                <button className="icon-btn sm" title="Remove this comment" onClick={() => notes.remove(n)}><Icon.X size={12} /></button>
              </div>
            ))}
          </Fragment>
        ),
      )}
      {lines.length > shown.length && <div className="ln hunk">… {lines.length - shown.length} more lines</div>}
    </div>
  );
}

export function Switch({ on, onChange, label }: { on: boolean; onChange: (v: boolean) => void; label?: string }) {
  return (
    <button role="switch" aria-checked={on} aria-label={label} className={`switch ${on ? 'on' : ''}`} onClick={() => onChange(!on)} />
  );
}

/** A setting: what it is on the left, its control on the right. A control without a name of its
 * own takes the row's title, so a screen reader says which switch it is on. */
export function Row({ title, desc, children, stack }: { title: ReactNode; desc?: ReactNode; children?: ReactNode; stack?: boolean }) {
  const id = useId();
  const ctl = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    for (const el of ctl.current?.querySelectorAll('.switch, .select, .input, .textarea, .seg') ?? []) {
      if (el.hasAttribute('aria-label') || el.hasAttribute('aria-labelledby')) continue;
      el.setAttribute('aria-labelledby', id);
      if (el.classList.contains('seg')) el.setAttribute('role', 'group');
    }
  });
  return (
    <div className={`row ${stack ? 'stack' : ''}`}>
      <div className="lbl">
        <b id={id}>{title}</b>
        {desc && <span>{desc}</span>}
      </div>
      {children && <div className="ctl" ref={ctl}>{children}</div>}
    </div>
  );
}

export function formatTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1000) return `${(n / 1000).toFixed(n >= 10000 ? 0 : 1)}k`;
  return String(n);
}

/** How long something has been going on, once that is worth saying. */
export function Elapsed({ since }: { since?: number }) {
  const [start] = useState(since ?? Date.now());
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  const ms = now - (since ?? start);
  return ms < 10000 ? null : <span className="elapsed" aria-hidden="true">{formatDuration(Math.floor(ms / 1000) * 1000)}</span>;
}

export function formatDuration(ms?: number): string {
  if (ms === undefined || ms < 0) return '';
  if (ms < 1000) return 'under a second';
  const s = ms / 1000;
  if (s < 60) return `${s.toFixed(s < 10 ? 1 : 0)}s`;
  const m = Math.floor(s / 60);
  return `${m}m ${Math.round(s % 60)}s`;
}

export function relativeDay(ms: number): string {
  const d = new Date(ms);
  const now = new Date();
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  if (ms >= start) return 'Today';
  if (ms >= start - 86400000) return 'Yesterday';
  if (ms >= start - 6 * 86400000) return 'Previous 7 days';
  if (ms >= start - 29 * 86400000) return 'Previous 30 days';
  return d.toLocaleDateString(undefined, { month: 'long', year: 'numeric' });
}

/** Asks before a step that is hard to undo. The question is the title, what follows it the text.
 * Null when it was closed without an answer. */
export function confirmAction(message: string, okLabel = 'OK', danger = false, cancelLabel = 'Cancel'): Promise<boolean | null> {
  const [, question, rest] = /^(.*?[?:])\s+([\s\S]*)$/.exec(message) ?? [null, message, ''];
  const box = document.createElement('dialog');
  box.className = 'modal ask';
  const add = (parent: Element, tag: string, className: string, text: string) => {
    const el = document.createElement(tag);
    el.className = className;
    el.textContent = text;
    parent.append(el);
    return el;
  };
  add(box, 'b', '', question.replace(/:$/, ''));
  if (rest) add(box, 'p', '', rest);
  const form = add(box, 'form', 'save-bar', '') as HTMLFormElement;
  form.method = 'dialog';
  const cancel = add(form, 'button', 'btn', cancelLabel) as HTMLButtonElement;
  const ok = add(form, 'button', danger ? 'btn danger' : 'btn primary', okLabel) as HTMLButtonElement;
  ok.value = 'ok';
  cancel.value = 'no';
  document.body.append(box);
  return new Promise((resolve) => {
    box.addEventListener('close', () => {
      box.remove();
      resolve(box.returnValue ? box.returnValue === 'ok' : null);
    });
    box.showModal();
    (danger ? cancel : ok).focus();
  });
}
