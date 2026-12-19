import { useEffect, useState } from 'react';
import { type Approval, type Chat, type Question, store } from '../lib/store';
import * as Icon from './icons';

export function ApprovalCard({ chat, a }: { chat: Chat; a: Approval }) {
  const [left, setLeft] = useState<number | null>(null);
  useEffect(() => {
    if (!a.timeoutSecs) return;
    const tick = () => setLeft(Math.max(0, Math.round(a.timeoutSecs! - (Date.now() - a.at) / 1000)));
    tick();
    const t = setInterval(tick, 1000);
    return () => clearInterval(t);
  }, [a]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = document.activeElement as HTMLElement | null;
      if (el && (el.tagName === 'TEXTAREA' || el.tagName === 'INPUT') && (el as HTMLTextAreaElement).value) return;
      if (e.key === 'y' && e.altKey) void store.resolveApproval(chat, a.id, true);
      if (e.key === 'n' && e.altKey) void store.resolveApproval(chat, a.id, false);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [chat, a]);
  // The summary ends with "(reason)"; show the reason as the explanation.
  const m = /^([\s\S]*?)\s*\(([^()]*)\)\s*$/.exec(a.summary);
  let what = m ? m[1] : a.summary;
  const why = friendlyReason(m ? m[2] : '');
  const shell = SHELLS.has(a.tool);
  if (shell) what = what.replace(/^run\s+`([\s\S]*)`$/, '$1');
  const title = shell ? 'Run this command?' : `Allow ${a.tool.replace(/_/g, ' ')}?`;
  return (
    <div className="ask-card" role="alertdialog" aria-label={title}>
      <div className="h">
        <Icon.Shield size={18} />
        {title}
      </div>
      {why && <div className="muted" style={{ fontSize: 13.5 }}>{why}</div>}
      <div className="sum">{what}</div>
      <div className="acts">
        <button className="btn primary" onClick={() => void store.resolveApproval(chat, a.id, true)}>
          <Icon.Check size={15} /> Allow
        </button>
        <button className="btn" onClick={() => void store.resolveApproval(chat, a.id, true, true)}>
          {shell ? 'Allow commands for this chat' : 'Allow for this chat'}
        </button>
        <button className="btn" onClick={() => void store.resolveApproval(chat, a.id, false)}>
          Deny
        </button>
        <span className="grow" />
        <span className="hint">
          Alt+Y / Alt+N{left !== null ? ` · denied in ${left}s` : ''}
        </span>
      </div>
    </div>
  );
}

const SHELLS = new Set(['pwsh', 'powershell', 'bash', 'shell', 'sh', 'cmd', 'exec_command', 'run_command']);

/** The policy's reason, in words for people. */
function friendlyReason(reason: string): string {
  if (/workspace-write mode requires approval for commands/i.test(reason)) return 'In Edit project mode the agent asks before running commands.';
  if (/read-only/i.test(reason)) return 'In Read only mode the agent asks before doing anything that changes files.';
  if (/outside the workspace/i.test(reason)) return 'This reaches outside the project folder.';
  if (/network/i.test(reason)) return 'This needs the internet.';
  return reason ? reason.charAt(0).toUpperCase() + reason.slice(1) + '.' : '';
}

export function QuestionCard({ chat, q }: { chat: Chat; q: Question }) {
  const [step, setStep] = useState(0);
  const [answers, setAnswers] = useState<Record<string, string | string[]>>({});
  const [picked, setPicked] = useState<string[]>([]);
  const [other, setOther] = useState('');
  const cur = q.questions[step];
  if (!cur) return null;
  const finish = (value: string | string[]) => {
    const next = { ...answers, [cur.question]: value };
    setAnswers(next);
    setPicked([]);
    setOther('');
    if (step + 1 < q.questions.length) setStep(step + 1);
    else void store.answer(chat, q.id, next);
  };
  return (
    <div className="ask-card" role="dialog" aria-label="Question from the agent">
      <div className="h">
        <Icon.Question size={18} />
        {cur.header || 'A question'}
        {q.questions.length > 1 && <span className="faint" style={{ fontWeight: 400, fontSize: 13 }}>{step + 1} of {q.questions.length}</span>}
      </div>
      <div style={{ fontSize: 15 }}>{cur.question}</div>
      <div className="q-opts">
        {cur.options.map((o, i) => {
          const on = picked.includes(o.label);
          return (
            <button
              key={o.label}
              className={`q-opt ${on ? 'on' : ''}`}
              onClick={() => {
                if (cur.multiSelect) setPicked(on ? picked.filter((x) => x !== o.label) : [...picked, o.label]);
                else finish(o.label);
              }}
            >
              <span className="n">{cur.multiSelect && on ? <Icon.Check size={13} /> : i + 1}</span>
              <span>
                <div>{o.label}</div>
                {o.description && <div className="d">{o.description}</div>}
              </span>
            </button>
          );
        })}
      </div>
      <div className="acts">
        <input
          className="input"
          placeholder="Or write your own answer…"
          value={other}
          onChange={(e) => setOther(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && other.trim()) finish(other.trim());
          }}
        />
        {cur.multiSelect && (
          <button className="btn primary" disabled={!picked.length && !other.trim()} onClick={() => finish(other.trim() ? [...picked, other.trim()] : picked)}>
            Continue
          </button>
        )}
        <button className="btn ghost" onClick={() => void store.answer(chat, q.id, null)}>
          Skip
        </button>
      </div>
    </div>
  );
}
