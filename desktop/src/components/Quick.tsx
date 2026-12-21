// The small box that opens from anywhere: one question, which starts a chat.

import { useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { native } from '../lib/bridge';
import * as Icon from './icons';

export function Quick() {
  const [text, setText] = useState('');
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const off = listen('quick-shown', () => box.current?.focus());
    return () => void off.then((stop) => stop());
  }, []);
  const send = () => {
    if (!text.trim()) return;
    void native.quickAsk(text.trim());
    setText('');
  };
  return (
    <div className="quick">
      <Icon.Mark size={22} />
      <textarea
        ref={box}
        autoFocus
        rows={3}
        aria-label="Ask ramharness"
        placeholder="Ask anything. Enter starts a new chat, Esc closes."
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Escape') void native.quickAsk(null);
          if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault();
            send();
          }
        }}
      />
      <button className="send" title="Start a chat" disabled={!text.trim()} onClick={send}><Icon.ArrowUp size={17} /></button>
    </div>
  );
}
