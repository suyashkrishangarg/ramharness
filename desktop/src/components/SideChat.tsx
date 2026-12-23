// A question on the side: a copy of the chat that only looks and answers.

import { useEffect, useRef, useState } from 'react';
import { type Chat, useStore } from '../lib/store';
import { ApprovalCard, QuestionCard } from './Prompts';
import { Thread } from './Thread';
import * as Icon from './icons';

export function SideChat({ chat }: { chat: Chat }) {
  const s = useStore();
  const [text, setText] = useState('');
  const end = useRef<HTMLDivElement>(null);
  const side = s.sideOf(chat);
  const asked = !!side && (side.transcript.items.length > side.from || !!side.optimistic);
  useEffect(() => {
    if (side?.busy) end.current?.scrollIntoView({ block: 'end' });
  });
  const send = () => {
    if (!text.trim()) return;
    setText('');
    void s.askAside(chat, text);
  };
  return (
    <>
      <div className="right-body side-chat">
        {asked ? (
          <Thread chat={side} />
        ) : (
          <div className="empty-note">
            Ask about this chat without adding to it. A side chat knows everything said so far, can read files, and
            changes nothing.
          </div>
        )}
        {side?.approvals.map((a) => <ApprovalCard key={a.id} chat={side} a={a} />)}
        {side?.questions.map((q) => <QuestionCard key={q.id} chat={side} q={q} />)}
        <div ref={end} />
      </div>
      <div className="side-box">
        <textarea
          autoFocus
          rows={2}
          aria-label="Ask on the side"
          placeholder={asked ? 'Ask more…' : 'Ask on the side…'}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey) {
              e.preventDefault();
              send();
            }
          }}
        />
        <div className="acts">
          {asked && !side.busy && (
            <>
              <button className="btn sm ghost" onClick={() => s.keepSide(chat)}>Make it its own chat</button>
              <button className="btn sm ghost" onClick={() => void s.closeSide(chat)}>Start over</button>
            </>
          )}
          <span className="grow" />
          {side?.busy && !text.trim() ? (
            <button className="send stop" title="Stop" onClick={() => void s.cancel(side)}><Icon.Stop size={16} /></button>
          ) : (
            <button className="send" title="Ask" disabled={!text.trim()} onClick={send}><Icon.ArrowUp size={17} /></button>
          )}
        </div>
      </div>
    </>
  );
}
