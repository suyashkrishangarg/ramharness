// Find in the chat. Matches are marked with the browser's highlights, so the messages are left alone.

import { useEffect, useMemo, useRef, useState } from 'react';
import * as Icon from './icons';

const MAX = 2000;

/** Every place `needle` is in the text under `root`, within one piece of text each. */
function search(root: Element, needle: string): Range[] {
  const out: Range[] = [];
  const n = needle.toLowerCase();
  if (!n) return out;
  const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walk.nextNode(); node && out.length < MAX; node = walk.nextNode()) {
    const text = node.textContent!.toLowerCase();
    for (let at = text.indexOf(n); at >= 0; at = text.indexOf(n, at + n.length)) {
      const range = document.createRange();
      range.setStart(node, at);
      range.setEnd(node, Math.min(at + n.length, node.textContent!.length));
      out.push(range);
    }
  }
  return out;
}

export function Find({ thread, version, onClose }: { thread: React.RefObject<HTMLDivElement>; version: number; onClose: () => void }) {
  const [text, setText] = useState('');
  const [at, setAt] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const found = useMemo(() => (thread.current ? search(thread.current, text) : []), [text, version]);
  const now = found.length ? ((at % found.length) + found.length) % found.length : 0;

  useEffect(() => {
    const marks = CSS.highlights;
    if (!marks) return;
    marks.set('found', new Highlight(...found));
    marks.set('found-now', new Highlight(...(found[now] ? [found[now]] : [])));
    return () => {
      marks.delete('found');
      marks.delete('found-now');
    };
  }, [found, now]);
  useEffect(() => {
    found[now]?.startContainer.parentElement?.scrollIntoView({ block: 'center' });
  }, [text, now]);

  const close = () => onClose();
  return (
    <div className="find" role="search">
      <input
        ref={input}
        autoFocus
        aria-label="Find in this chat"
        placeholder="Find in this chat"
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          setAt(0);
        }}
        onKeyDown={(e) => {
          if (e.key === 'Escape') close();
          if (e.key === 'Enter') {
            e.preventDefault();
            setAt(now + (e.shiftKey ? -1 : 1));
          }
        }}
      />
      <span className="d" aria-live="polite">{text ? (found.length ? `${now + 1} of ${found.length}` : 'Nothing found') : ''}</span>
      <button className="icon-btn sm" title="Previous (Shift+Enter)" disabled={!found.length} onClick={() => setAt(now - 1)}><Icon.ChevronDown size={14} style={{ transform: 'rotate(180deg)' }} /></button>
      <button className="icon-btn sm" title="Next (Enter)" disabled={!found.length} onClick={() => setAt(now + 1)}><Icon.ChevronDown size={14} /></button>
      <button className="icon-btn sm" title="Close (Esc)" onClick={close}><Icon.X size={14} /></button>
    </div>
  );
}
