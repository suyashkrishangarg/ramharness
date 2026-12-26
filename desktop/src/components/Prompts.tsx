import { useEffect, useState } from 'react';
import { keys } from '../lib/platform';
import { relativeTo } from '../lib/bridge';
import { type Approval, type Chat, type Question, store } from '../lib/store';
import { extractChange } from '../lib/transcript';
import { DiffView, Markdown } from './common';
import { MODES } from './Composer';
import * as Icon from './icons';

export function ApprovalCard({ chat, a }: { chat: Chat; a: Approval }) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = document.activeElement as HTMLElement | null;
      if (el && (el.tagName === 'TEXTAREA' || el.tagName === 'INPUT') && (el as HTMLTextAreaElement).value) return;
      if (e.code === 'KeyY' && e.altKey) void store.resolveApproval(chat, a.id, true);
      if (e.code === 'KeyN' && e.altKey) void store.resolveApproval(chat, a.id, false);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [chat, a]);
  // The summary ends with "(reason)"; show the reason as the explanation.
  const m = /^([\s\S]*?)\s*\(([^()]*)\)\s*$/.exec(a.summary);
  let what = m ? m[1] : a.summary;
  const why = friendlyReason(m ? m[2] : '');
  if (a.tool === 'exit_plan_mode') return <PlanCard chat={chat} a={a} plan={what} />;
  const shell = SHELLS.has(a.tool);
  if (shell) what = what.replace(/^run\s+`([\s\S]*)`$/, '$1');
  const change = extractChange(a.tool, a.args);
  const site = a.tool === 'browser' ? siteOf(a.args?.url) : '';
  const read = a.tool === 'web_fetch' ? siteOf(a.args?.url) : '';
  if (read) what = String(a.args?.url);
  const title = site ? `Use ${site} in the browser?` : read ? `Read ${read}?` : shell ? 'Run this command?' : change ? 'Make this change?' : `Allow ${a.tool.replace(/_/g, ' ')}?`;
  const purpose = typeof a.args?.description === 'string' ? a.args.description : '';
  return (
    <div className="ask-card" role="alertdialog" aria-label={title}>
      <div className="h">{title}</div>
      {purpose && <p className="q">{purpose}</p>}
      {why && !site && <p>{why}</p>}
      {site && <p>The agent can then read, click and type there in this chat. It asks you again before it orders or pays, and leaves passwords and cards to you.</p>}
      {read && <p>The agent can then read the other pages of this site in this chat without asking.</p>}
      {change ? (
        <div className="io">
          {change.kind !== 'patch' && <div className="io-head">{relativeTo(chat.project, change.path)}</div>}
          <DiffView change={change} />
        </div>
      ) : (
        !site && <div className="sum">{what}</div>
      )}
      <div className="acts">
        <button className="btn primary" title="Alt+Y" onClick={() => void store.resolveApproval(chat, a.id, true)}>
          {site || read ? 'Allow this site' : 'Allow once'} <span className="kbd">{keys('Alt Y')}</span>
        </button>
        <button className="btn" onClick={() => void store.resolveApproval(chat, a.id, true, true)}>
          {site ? 'Allow every site in this chat' : shell ? 'Allow commands in this chat' : read ? 'Read any page in this chat' : 'Allow in this chat'}
        </button>
        <span className="grow" />
        <button className="btn ghost" title="Alt+N" onClick={() => void store.resolveApproval(chat, a.id, false)}>
          Deny <span className="kbd">{keys('Alt N')}</span>
        </button>
      </div>
    </div>
  );
}

/** The finished plan, to read and start, or to keep working on. */
function PlanCard({ chat, a, plan }: { chat: Chat; a: Approval; plan: string }) {
  return (
    <div className="ask-card" role="alertdialog" aria-label="Start on this plan?">
      <div className="h">Start on this plan?</div>
      <div className="sum plan">
        <Markdown text={plan} />
      </div>
      <div className="acts">
        <button className="btn primary" title="Alt+Y" onClick={() => void store.resolveApproval(chat, a.id, true)}>
          Start <span className="kbd">{keys('Alt Y')}</span>
        </button>
        <span className="d">In {MODES.find((m) => m.id === chat.mode)?.label ?? 'Edit files'} mode</span>
        <span className="grow" />
        <button className="btn ghost" title="Alt+N" onClick={() => void store.resolveApproval(chat, a.id, false)}>
          Keep planning <span className="kbd">{keys('Alt N')}</span>
        </button>
      </div>
    </div>
  );
}

const SHELLS = new Set(['pwsh', 'powershell', 'bash', 'shell', 'sh', 'cmd', 'exec_command', 'run_command']);

/** The host of an address, as people say it. */
function siteOf(url: unknown): string {
  try {
    return new URL(String(url)).host.replace(/^www\./, '');
  } catch {
    return '';
  }
}

/** The policy's reason, in words for people. */
function friendlyReason(reason: string): string {
  if (/workspace-write mode requires approval for commands/i.test(reason)) return 'In Edit files mode the agent asks before running commands.';
  if (/extension and browser calls/i.test(reason)) return 'In Edit files mode the agent asks before using the web or a connector.';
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
  // The hand-over card brings its own way to skip; a second button would do something else.
  const skips = cur.options.some((o) => /^skip\b/i.test(o.label));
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
        {cur.header || 'A question'}
        {q.questions.length > 1 && <span className="d">{step + 1} of {q.questions.length}</span>}
      </div>
      <p className="q">{cur.question}</p>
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
        {!skips && (
          <button className="btn ghost" onClick={() => void store.answer(chat, q.id, null)}>
            Skip
          </button>
        )}
      </div>
    </div>
  );
}
