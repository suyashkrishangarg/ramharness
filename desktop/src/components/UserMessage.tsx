// What you said, with its versions: editing a message starts the chat again from there and
// keeps what was.

import { useLayoutEffect, useRef, useState } from 'react';
import { splitFiles, withWords } from '../lib/attach';
import { versions } from '../lib/branches';
import { type Chat, useStore } from '../lib/store';
import type { Item } from '../lib/transcript';
import { CopyButton } from './common';
import * as Icon from './icons';

type UserItem = Extract<Item, { kind: 'user' }>;

/** Files as chips, and a very long message folded. */
export function Bubble({ text: prompt, pending }: { text: string; pending?: boolean }) {
  const [open, setOpen] = useState(false);
  const { text, files } = splitFiles(prompt);
  const long = text.length > 1200 || text.split('\n').length > 16;
  return (
    <>
      {files.length > 0 && (
        <div className="imgs">
          {files.map((name) => (
            <span key={name} className="file-chip"><Icon.File size={14} /><span>{name}</span></span>
          ))}
        </div>
      )}
      {text && (
        <div className={`bubble ${pending ? 'pending' : ''}`}>
          <div className={long && !open ? 'folded' : ''}>{text}</div>
          {long && <button className="more" onClick={() => setOpen(!open)}>{open ? 'Show less' : 'Show all'}</button>}
        </div>
      )}
    </>
  );
}

/** The first snapshot of the files taken at or after this message. */
function checkpointAfter(items: Item[], item: Item): string | undefined {
  for (const it of items.slice(items.indexOf(item))) if (it.kind === 'turnEnd' && it.checkpoint) return it.checkpoint;
  return undefined;
}

function Editor({ item, checkpoint, onSend, onCancel }: { item: UserItem; checkpoint?: string; onSend: (text: string, undo: boolean) => void; onCancel: () => void }) {
  const [text, setText] = useState(() => splitFiles(item.text).text);
  const [undo, setUndo] = useState(false);
  const box = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = box.current!;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 360)}px`;
  }, [text]);
  const send = () => text.trim() && onSend(text, undo);
  return (
    <div className="msg-edit">
      <textarea
        ref={box}
        autoFocus
        aria-label="Edit your message"
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Escape') onCancel();
          if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault();
            send();
          }
        }}
      />
      <div className="acts">
        {checkpoint ? (
          <label><input type="checkbox" checked={undo} onChange={(e) => setUndo(e.target.checked)} /> Undo the file changes made since</label>
        ) : (
          <span className="d">The reply you have now is kept as another version.</span>
        )}
        <button className="btn sm" onClick={onCancel}>Cancel</button>
        <button className="btn sm primary" disabled={!text.trim()} onClick={send}>Send</button>
      </div>
    </div>
  );
}

export function UserMessage({ chat, item }: { chat: Chat; item: UserItem }) {
  const s = useStore();
  const [editing, setEditing] = useState(false);
  const turn = chat.transcript.prompts().indexOf(item);
  const side = !!chat.sessionId && !!s.meta[chat.sessionId]?.side;
  const { ids, at } = turn >= 0 && chat.sessionId && !side ? versions(s.meta, chat.sessionId, turn) : { ids: [], at: 0 };
  const canEdit = turn >= 0 && !chat.busy && !side;
  if (editing && canEdit) {
    const checkpoint = checkpointAfter(chat.transcript.items, item);
    return (
      <div className="msg-wrap">
        <Editor
          item={item}
          checkpoint={checkpoint}
          onCancel={() => setEditing(false)}
          onSend={(text, undo) => {
            setEditing(false);
            void s.resend(chat, turn, withWords(item.text, text), undo ? checkpoint : undefined);
          }}
        />
      </div>
    );
  }
  const step = (by: number) => void s.showVersion(chat, ids[at + by]);
  return (
    <div className={`msg-wrap ${ids.length > 1 || item.unsent ? 'versioned' : ''}`}>
      <div className="msg-user">
        <div>
          {item.images && (
            <div className="imgs">{item.images.map((src, n) => <img key={n} src={src} alt="Attached" />)}</div>
          )}
          <Bubble text={item.text} pending={item.pending} />
          {item.unsent && <div className="bubble-note">Not sent</div>}
          {item.steer && (
            <div className="bubble-note">
              {item.pending ? 'Sending: read at the next step' : item.unread ? 'Not read: the turn stopped first' : 'Sent while it worked'}
            </div>
          )}
        </div>
      </div>
      <div className="msg-actions">
        <span className="acts">
          <CopyButton text={item.text} />
          {canEdit && (
            <button className="icon-btn sm" title="Edit and send again" onClick={() => setEditing(true)}>
              <Icon.Pencil size={14} />
            </button>
          )}
          {item.unsent && !chat.busy && (
            <button className="icon-btn sm" title="Send again" onClick={() => void s.sendAgain(chat, item)}>
              <Icon.Retry size={14} />
            </button>
          )}
          {item.unread && !chat.busy && (
            <button className="icon-btn sm" title="Send it now" onClick={() => void s.send(chat, item.text)}>
              <Icon.ArrowUp size={14} />
            </button>
          )}
        </span>
        {ids.length > 1 && (
          <span className="versions">
            <button className="icon-btn sm" title="Earlier version" disabled={at < 1} onClick={() => step(-1)}>
              <Icon.Chevron size={14} style={{ transform: 'rotate(180deg)' }} />
            </button>
            <span aria-label={`Version ${at + 1} of ${ids.length}`}>{at + 1} / {ids.length}</span>
            <button className="icon-btn sm" title="Later version" disabled={at >= ids.length - 1} onClick={() => step(1)}>
              <Icon.Chevron size={14} />
            </button>
          </span>
        )}
      </div>
    </div>
  );
}
