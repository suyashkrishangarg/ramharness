import { Suspense, lazy, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { hasParts, splitParts } from '../lib/genui';
import { type Item } from '../lib/transcript';
import { diffStats, summarize } from '../lib/transcript';
import { relativeTo, shortPath } from '../lib/bridge';
import type { Chat } from '../lib/store';
import { store } from '../lib/store';
import { MANAGE_USAGE, modelName } from '../lib/models';
import { speech } from '../lib/speech';
import { ArtifactCard, InlineDiagram } from './Artifacts';
import { CopyButton, DiffView, Elapsed, Markdown, confirmAction, formatDuration, formatTokens } from './common';
import * as Icon from './icons';
import { Bubble, UserMessage } from './UserMessage';

const GenUI = lazy(() => import('./GenUI'));

function AssistantBody({ text, streaming, chat }: { text: string; streaming: boolean; chat: Chat }) {
  if (!hasParts(text)) return <Markdown text={text} streaming={streaming} />;
  const parts = splitParts(text, store.settings.generativeUi);
  return (
    <>
      {parts.map((p, i) =>
        p.kind === 'md' ? (
          <Markdown key={i} text={p.text} streaming={streaming && i === parts.length - 1} />
        ) : p.kind === 'artifact' ? (
          p.block.kind === 'mermaid' ? (
            <InlineDiagram key={i} chat={chat} block={p.block} live={streaming} />
          ) : (
            <ArtifactCard key={i} chat={chat} {...p.block} live={streaming} />
          )
        ) : (
          <Suspense key={i} fallback={<div className="genui-loading">Drawing…</div>}>
            <GenUI code={p.code} streaming={streaming && p.open} dark={store.dark} onSend={(t) => void store.send(chat, t)} />
          </Suspense>
        ),
      )}
    </>
  );
}

type ToolItem = Extract<Item, { kind: 'tool' }>;
type Work = Extract<Item, { kind: 'tool' | 'thinking' }>;
type Block = { kind: 'item'; item: Item } | { kind: 'steps'; work: Work[]; key: string };

/** Thoughts and tool calls that follow each other are one piece of work. */
function blocks(items: Item[]): Block[] {
  const out: Block[] = [];
  for (const item of items) {
    const last = out[out.length - 1];
    if (item.kind === 'tool' || item.kind === 'thinking') {
      // A question being asked shows as its own card below the thread.
      if (item.kind === 'tool' && item.tool === 'ask_user' && item.status === 'running') continue;
      if (last && last.kind === 'steps') last.work.push(item);
      else out.push({ kind: 'steps', work: [item], key: item.id });
    } else if (item.kind !== 'assistant' || item.text || item.streaming) out.push({ kind: 'item', item });
  }
  return out;
}

const VERBS: [RegExp, string, string, string, string][] = [
  [/^(read|view|notebook_read)/, 'Read', 'file', 'Reading', 'Read'],
  [/^(edit|apply_patch|notebook_edit|multi_edit)/, 'Edited', 'file', 'Editing', 'Edit'],
  [/^write/, 'Wrote', 'file', 'Writing', 'Write'],
  [/^(shell|bash|pwsh|powershell|exec)/, 'Ran', 'command', 'Running', 'Run'],
  [/^list_dir/, 'Listed', 'folder', 'Listing', 'List'],
  [/^(grep|glob|search|find|list)/, 'Searched', 'time', 'Searching', 'Search'],
  [/^web_fetch/, 'Fetched', 'page', 'Fetching', 'Fetch'],
  [/^web_search/, 'Searched the web', '', 'Searching the web', 'Search the web'],
  [/^todo/, 'Updated the plan', '', 'Updating the plan', 'Update the plan'],
  [/^skill/, 'Used', 'skill', 'Using', 'Use'],
  [/^exit_plan_mode/, 'Planned', '', 'Showing the plan', 'Show the plan'],
  [/^ask_user/, 'Asked you', '', 'Asking you', 'Ask you'],
  [/^(agent|subagent|spawn|task$)/, 'Delegated', 'task', 'Delegating', 'Delegate'],
  [/^run_program/, 'Ran', 'program', 'Running', 'Run'],
  [/^job_output/, 'Checked on', 'background command', 'Checking on', 'Check on'],
  [/^job_input/, 'Answered', 'running command', 'Answering', 'Answer'],
  [/^job_stop/, 'Stopped', 'background command', 'Stopping', 'Stop'],
  [/^tool_search/, 'Loaded more tools', '', 'Loading more tools', 'Load more tools'],
  [/^memory/, 'Updated memory', '', 'Updating memory', 'Update memory'],
];

/** A call that was denied, or a file change that failed: it did not do what it was asked to. */
const notDone = (t: ToolItem) =>
  t.status === 'denied' || ((t.status === 'failed' || t.status === 'interrupted') && /^(write|edit|apply_patch|notebook_edit|multi_edit)/.test(t.tool));

function describe(all: ToolItem[]): string {
  const did = all.filter((t) => !notDone(t));
  const tools = did.length ? did : all;
  const counts = new Map<string, { verb: string; noun: string; n: number }>();
  for (const t of tools) {
    const hit = VERBS.find(([re]) => re.test(t.tool));
    const verb = hit ? hit[did.length ? 1 : 4] : `${did.length ? 'Used' : 'Use'} ${t.tool}`;
    const noun = hit ? hit[2] : '';
    const c = counts.get(verb) ?? { verb, noun, n: 0 };
    c.n++;
    counts.set(verb, c);
  }
  const parts = [...counts.values()].map(({ verb, noun, n }) =>
    noun ? `${verb} ${n} ${noun}${n === 1 ? '' : noun === 'search' ? 'es' : 's'}` : n > 1 ? `${verb} ×${n}` : verb,
  );
  const s = parts.map((part, i) => (i ? part.charAt(0).toLowerCase() + part.slice(1) : part)).join(', ');
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/** What one call did, is doing or was to do, in a word: "Wrote", "Writing", "Write". */
function toolLabel(tool: string, form: 'did' | 'doing' | 'todo' = 'did'): string {
  if (tool.startsWith('mcp__')) return tool.split('__').slice(1).join(' · ');
  const hit = VERBS.find(([re]) => re.test(tool));
  if (hit) return hit[form === 'did' ? 1 : form === 'doing' ? 3 : 4];
  const name = tool.replace(/_/g, ' ');
  return name.charAt(0).toUpperCase() + name.slice(1);
}

// Not memoized: the transcript updates tool items in place.
function ToolRow({ t, root, defaultOpen }: { t: ToolItem; root: string; defaultOpen: boolean }) {
  const [open, setOpen] = useState(defaultOpen);
  const I = Icon.toolIcon(t.tool);
  const stats = t.change ? diffStats(t.change) : null;
  // Under a second says nothing worth reading.
  const dur = t.startedAt && t.endedAt && t.endedAt - t.startedAt >= 1000 ? formatDuration(t.endedAt - t.startedAt) : '';
  // A command in the model's own words; the command itself is one click away.
  const said = typeof t.args?.command === 'string' && typeof t.args.description === 'string' ? t.args.description : '';
  const argText = t.args && !t.change ? JSON.stringify(t.args, null, 2) : '';
  return (
    <div className="tool">
      <button className="tool-row" onClick={() => setOpen(!open)} aria-expanded={open}>
        {t.status === 'running' ? <span className="spin" /> : <I size={15} className="ic" />}
        {!said && <span className="name">{toolLabel(t.tool, t.status === 'running' ? 'doing' : notDone(t) ? 'todo' : 'did')}{typeof t.args?.pattern === 'string' && ' for'}</span>}
        <span className={`sum ${said ? 'said' : ''}`} title={t.summary}>{said || (t.args ? summarize(t.tool, t.args, (path) => shortPath(root, path)) : shortPath(root, t.summary))}</span>
        {stats && (stats.add > 0 || stats.del > 0) && (
          <span className="stats">
            <span className="stat-add">+{stats.add}</span> <span className="stat-del">−{stats.del}</span>
          </span>
        )}
        <span className={`st ${t.status}`}>
          {t.status === 'denied' ? 'denied' : t.status === 'failed' ? 'failed' : t.status === 'interrupted' ? 'stopped' : t.status === 'running' ? <Elapsed since={t.startedAt} /> : dur}
        </span>
      </button>
      {open && (
        <div className="tool-detail">
          {t.change && (
            <div className="io">
              <div className="io-head">
                <span>{t.change.kind === 'patch' ? 'patch' : relativeTo(root, t.change.path)}</span>
              </div>
              <DiffView change={t.change} />
            </div>
          )}
          {argText && (
            <div className="io">
              <div className="io-head">
                <span>Input</span>
                <CopyButton text={argText} />
              </div>
              <pre>{typeof t.args?.command === 'string' ? t.args.command : argText}</pre>
            </div>
          )}
          {t.output && !(t.change && t.status === 'done') && (
            <div className="io">
              <div className="io-head">
                <span>{t.status === 'denied' ? 'Why it was denied' : 'Output'}</span>
                <CopyButton text={t.output} />
              </div>
              <pre>{t.output}</pre>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/** What the model thought, folded away once it answers. */
function Thinking({ item, live }: { item: Extract<Item, { kind: 'thinking' }>; live: boolean }) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (live && box.current) box.current.scrollTop = box.current.scrollHeight;
  });
  const time = item.startedAt && item.endedAt ? formatDuration(Math.max(1000, item.endedAt - item.startedAt)) : '';
  const shown = open || live;
  return (
    <div className="steps">
      <button className={`steps-head ${shown ? 'open' : ''}`} onClick={() => setOpen(!open)} aria-expanded={shown}>
        <Icon.Chevron size={14} className="chev" />
        <span>{live ? 'Thinking…' : time ? `Thought for ${time}` : 'Thought it through'}</span>
        {live && <Elapsed since={item.startedAt} />}
      </button>
      {shown && (
        <div className={`thought ${live && !open ? 'live' : ''}`} ref={box}>
          {item.text.trim()}
        </div>
      )}
    </div>
  );
}

/** Rows shown while it works; the rest are a click away. */
const LIVE_ROWS = 4;

function Steps({ work, root, live, busy }: { work: Work[]; root: string; live: boolean; busy: boolean }) {
  const mode = store.settings.steps;
  const [open, setOpen] = useState<boolean | null>(null);
  const row = (w: Work) =>
    w.kind === 'tool' ? <ToolRow key={w.id} t={w} root={root} defaultOpen={mode === 'details'} /> : <Thinking key={w.id} item={w} live={w.streaming && busy} />;
  // One step is one line; a heading above it would say the same thing twice.
  if (work.length === 1) return <div className="steps single">{row(work[0])}</div>;
  const tools = work.filter((w): w is ToolItem => w.kind === 'tool');
  const isOpen = open ?? (mode !== 'summary' || live);
  const count = (status: ToolItem['status']) => tools.filter((t) => t.status === status).length;
  const changed = tools.reduce((n, t) => {
    const d = t.change && t.status === 'done' ? diffStats(t.change) : { add: 0, del: 0 };
    return { add: n.add + d.add, del: n.del + d.del };
  }, { add: 0, del: 0 });
  // A blink of thought between two steps says nothing; the setting that shows everything keeps it.
  const worth = mode === 'details' ? work : work.filter((w) => w.kind === 'tool' || w.streaming || !w.endedAt || !w.startedAt || w.endedAt - w.startedAt > 3000);
  const rows = open === null && live && mode === 'summary' ? worth.slice(-LIVE_ROWS) : worth;
  return (
    <div className="steps">
      <button className={`steps-head ${isOpen ? 'open' : ''}`} onClick={() => setOpen(!isOpen)} aria-expanded={isOpen}>
        <Icon.Chevron size={14} className="chev" />
        <span>{tools.length ? describe(tools) : 'Thought it through'}</span>
        {changed.add + changed.del > 0 && <span><span className="stat-add">+{changed.add}</span> <span className="stat-del">−{changed.del}</span></span>}
        {count('denied') > 0 && <span className="step-bad">{count('denied')} denied</span>}
        {count('failed') > 0 && <span className="d">{count('failed')} failed</span>}
      </button>
      {isOpen && <div className="steps-body">{rows.map(row)}</div>}
    </div>
  );
}

/** A plain-words headline for engine and provider errors; the raw text folds away. */
export function explainError(text: string): { title: string; fix?: 'keys' | 'models' | 'engine' | 'usage' } {
  if (/subscription_sharing_usage_limit_exceeded/.test(text)) return { title: 'Usage limit reached. Check your ChatGPT plan, or the limit for this app, in ChatGPT.', fix: 'usage' };
  if (/continue with chatgpt|subscription_sharing_/i.test(text)) return { title: text.replace(/^provider error:\s*/i, '').split('\n')[0], fix: 'keys' };
  const start = /^The engine (could not start|stopped)\.?\s+(?:(?:error|ramharness): )?(.+)/.exec(text);
  if (start) return { title: `The engine ${start[1]}: ${start[2].slice(0, 200)}`, fix: 'engine' };
  const http = /HTTP (\d{3})/.exec(text)?.[1];
  if (http === '429' || /quota|rate.?limit/i.test(text)) return { title: 'The model provider is rate-limiting you, or the quota is used up. Try again later or pick another model.', fix: 'models' };
  if (http === '401' || http === '403' || /api key|unauthori[sz]ed|invalid.*key/i.test(text)) {
    if (/not set|missing/i.test(text)) return { title: 'This provider needs an API key.', fix: 'keys' };
    return { title: 'The provider did not accept the API key.', fix: 'keys' };
  }
  if (/_API_KEY/.test(text)) return { title: 'This provider needs an API key.', fix: 'keys' };
  if (http === '404' || /model.*not found|unknown model/i.test(text)) return { title: 'The provider does not know this model name.', fix: 'models' };
  if (/connect|refused|error sending request|timed? ?out|dns/i.test(text)) return { title: 'Could not reach the model server. Is it running, and is the address right?', fix: 'keys' };
  if (/not found|engine/i.test(text) && /ramharness/i.test(text)) return { title: 'The engine could not start.', fix: 'engine' };
  if (/^provider error/i.test(text) || http) return { title: 'The model provider returned an error.', fix: 'models' };
  return { title: text.split('\n')[0].slice(0, 240) };
}

function ErrorLine({ text }: { text: string }) {
  const [open, setOpen] = useState(false);
  const { title, fix } = explainError(text);
  const more = title !== text;
  return (
    <div className="status-line error">
      <div className="line">
        <span className="grow">{title}</span>
        {fix && (
          <button className="btn sm" onClick={() => (fix === 'usage' ? void openUrl(MANAGE_USAGE) : store.openSettings(fix))}>
            {fix === 'usage' ? 'Manage usage' : fix === 'keys' ? 'Providers' : fix === 'models' ? 'Models' : 'Engine'}
          </button>
        )}
        {more && (
          <button className="btn sm ghost" onClick={() => setOpen(!open)}>
            {open ? 'Hide details' : 'Details'}
          </button>
        )}
      </div>
      {open && <pre className="err-detail">{text}</pre>}
    </div>
  );
}

function ReadAloud({ id, text }: { id: string; text: string }) {
  const reading = useSyncExternalStore(speech.subscribe, speech.current) === id;
  return (
    <button className="icon-btn sm" title={reading ? 'Stop reading' : 'Read aloud'} onClick={() => speech.toggle(id, text)}>
      {reading ? <Icon.Stop size={14} /> : <Icon.Speaker size={14} />}
    </button>
  );
}

function TurnEnd({ item, chat, turn, answer, last }: { item: Extract<Item, { kind: 'turnEnd' }>; chat: Chat; turn: number; answer?: string; last: boolean }) {
  const u = item.usage;
  const facts = store.settings.showTurnStats
    ? [
        item.durationMs !== undefined && `${item.status === 'cancelled' ? 'Stopped after' : 'Worked for'} ${formatDuration(item.durationMs)}`,
        u?.total_tokens && `${formatTokens(u.total_tokens)} tokens`,
        item.model && modelName(item.model),
      ].filter(Boolean)
    : [];
  return (
    <div className={`turn-end ${last ? 'last' : ''}`}>
      <span className="acts">
        {answer && <CopyButton text={answer} title="Copy answer" />}
        {answer && <ReadAloud id={item.id} text={answer} />}
        {turn >= 0 && !chat.busy && !chat.from && (
          <button className="icon-btn sm" title="Try again: this reply is kept as another version" onClick={() => void store.resend(chat, turn, chat.transcript.prompts()[turn].text)}>
            <Icon.Retry size={14} />
          </button>
        )}
        {item.checkpoint && !chat.busy && (
          <button
            className="icon-btn sm"
            title="Undo this turn's file changes"
            onClick={() => {
              void confirmAction('Restore the files this turn changed to how they were before it?', 'Restore files').then((ok) => { if (ok) void store.rewind(chat, item.checkpoint!); });
            }}
          >
            <Icon.Undo size={14} />
          </button>
        )}
      </span>
      <span className="facts" title={u ? `${u.input_tokens ?? 0} tokens in, ${u.cached_input_tokens ?? 0} of them cached, ${u.output_tokens ?? 0} out` : undefined}>{facts.join(' · ')}</span>
    </div>
  );
}

function lastTurnEnd(items: Item[]): Item | undefined {
  for (let i = items.length - 1; i >= 0; i--) if (items[i].kind === 'turnEnd') return items[i];
  return undefined;
}

export function Thread({ chat }: { chat: Chat }) {
  const t = chat.transcript;
  const list = blocks(chat.from ? t.items.slice(chat.from) : t.items);
  let turn = -1;
  let lastAnswer = '';
  const lastIndex = list.length - 1;
  const made = store.artifacts(chat);
  return (
    <>
      {list.map((b, i) => {
        if (b.kind === 'steps') {
          return (
            <div key={b.key}>
              <Steps work={b.work} root={chat.project} live={chat.busy && i === lastIndex} busy={chat.busy} />
              {made.filter((a) => b.work.some((x) => x.id === a.madeBy)).map((a) => (
                <ArtifactCard key={a.id} chat={chat} id={a.id} title={a.title} kind={a.kind} live={chat.busy} />
              ))}
            </div>
          );
        }
        const it = b.item;
        switch (it.kind) {
          case 'user':
            if (it.seq !== undefined) turn = t.prompts().indexOf(it);
            lastAnswer = '';
            return <UserMessage key={it.id} chat={chat} item={it} />;
          case 'assistant':
            lastAnswer = it.text;
            return (
              <div key={it.id} className="msg-ai">
                <AssistantBody text={it.text} streaming={it.streaming && chat.busy} chat={chat} />
              </div>
            );
          case 'note':
            return (
              <div key={it.id} className="note"><b>{it.source}</b> {it.text}</div>
            );
          case 'status':
            return it.tone === 'error' ? <ErrorLine key={it.id} text={it.text} /> : (
              <div key={it.id} className="status-line">
                {it.text}
              </div>
            );
          case 'turnEnd':
            return (
              <div key={it.id}>
                <TurnEnd item={it} chat={chat} turn={turn} answer={lastAnswer} last={i === lastIndex} />
                {chat.plan && !chat.busy && it.status === 'completed' && it === lastTurnEnd(t.items) && (
                  <div className="plan-go">
                    <button
                      className="btn primary"
                      onClick={() => {
                        void store.setMode(chat, { plan: false }).then(() => store.send(chat, 'Go ahead with the plan.'));
                      }}
                    >
                      Carry out this plan
                    </button>
                    <span className="d">Leaves plan mode and lets the agent make the changes. Or reply to change the plan.</span>
                  </div>
                )}
              </div>
            );
          default:
            return null;
        }
      })}
      {chat.optimistic && (
        <div className="msg-user">
          <div>
            {chat.optimistic.images.length > 0 && (
              <div className="imgs">
                {chat.optimistic.images.map((im, i) => (
                  <img key={i} src={im.dataUrl} alt={im.name} />
                ))}
              </div>
            )}
            <Bubble text={chat.optimistic.text} pending />
          </div>
        </div>
      )}
      {chat.busy && !t.items.some((x) => (x.kind === 'assistant' || x.kind === 'thinking') && x.streaming) && !t.items.some((x) => x.kind === 'tool' && x.status === 'running') && (
        <div className="thinking">
          <span className="mark-anim">
            <Icon.Mark size={22} />
          </span>
          <span>{chat.approvals.length ? 'Waiting for your approval' : chat.questions.length ? 'Waiting for your answer' : t.activity || 'Thinking'}</span>
          <Elapsed key={`${t.items.length}/${t.activity}`} />
        </div>
      )}
    </>
  );
}
