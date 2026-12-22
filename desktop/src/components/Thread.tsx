import { Suspense, lazy, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { hasParts, splitParts } from '../lib/genui';
import { type Item } from '../lib/transcript';
import { diffStats } from '../lib/transcript';
import { relativeTo } from '../lib/bridge';
import type { Chat } from '../lib/store';
import { store } from '../lib/store';
import { MANAGE_USAGE, modelName } from '../lib/models';
import { speech } from '../lib/speech';
import { ArtifactCard, InlineDiagram } from './Artifacts';
import { CopyButton, DiffView, Markdown, confirmAction, formatDuration, formatTokens } from './common';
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
type Block = { kind: 'item'; item: Item } | { kind: 'steps'; tools: ToolItem[]; key: string };

function blocks(items: Item[]): Block[] {
  const out: Block[] = [];
  for (const item of items) {
    const last = out[out.length - 1];
    if (item.kind === 'tool') {
      // A question being asked shows as its own card below the thread.
      if (item.tool === 'ask_user' && item.status === 'running') continue;
      if (last && last.kind === 'steps') last.tools.push(item);
      else out.push({ kind: 'steps', tools: [item], key: item.id });
    } else out.push({ kind: 'item', item });
  }
  return out;
}

const VERBS: [RegExp, string, string, string, string][] = [
  [/^(read|view|notebook_read)/, 'Read', 'file', 'Reading', 'Read'],
  [/^(edit|apply_patch|notebook_edit|multi_edit)/, 'Edited', 'file', 'Editing', 'Edit'],
  [/^write/, 'Wrote', 'file', 'Writing', 'Write'],
  [/^(shell|bash|pwsh|powershell|exec)/, 'Ran', 'command', 'Running', 'Run'],
  [/^(grep|glob|search|find|list)/, 'Searched', 'time', 'Searching', 'Search'],
  [/^web_fetch/, 'Fetched', 'page', 'Fetching', 'Fetch'],
  [/^web_search/, 'Searched the web', '', 'Searching the web', 'Search the web'],
  [/^todo/, 'Updated the plan', '', 'Updating the plan', 'Update the plan'],
  [/^exit_plan_mode/, 'Planned', '', 'Showing the plan', 'Show the plan'],
  [/^ask_user/, 'Asked you', '', 'Asking you', 'Ask you'],
  [/^(agent|subagent|spawn)/, 'Delegated', 'task', 'Delegating', 'Delegate'],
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
  const dur = t.startedAt && t.endedAt ? formatDuration(t.endedAt - t.startedAt) : '';
  const argText = t.args && !t.change ? JSON.stringify(t.args, null, 2) : '';
  return (
    <div className="tool">
      <button className="tool-row" onClick={() => setOpen(!open)} aria-expanded={open}>
        {t.status === 'running' ? <span className="spin" /> : <I size={15} className="ic" />}
        <span className="name">{toolLabel(t.tool, t.status === 'running' ? 'doing' : notDone(t) ? 'todo' : 'did')}</span>
        <span className="sum" title={t.summary}>{relativeTo(root, t.summary)}</span>
        {stats && (stats.add > 0 || stats.del > 0) && (
          <span>
            <span className="stat-add">+{stats.add}</span> <span className="stat-del">−{stats.del}</span>
          </span>
        )}
        <span className={`st ${t.status}`}>
          {t.status === 'denied' ? 'denied' : t.status === 'failed' ? 'failed' : t.status === 'interrupted' ? 'stopped' : dur}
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
      </button>
      {shown && (
        <div className={`thought ${live && !open ? 'live' : ''}`} ref={box}>
          {item.text.trim()}
        </div>
      )}
    </div>
  );
}

function Steps({ tools, root, live }: { tools: ToolItem[]; root: string; live: boolean }) {
  const expand = store.settings.expandTools;
  const running = tools.some((t) => t.status === 'running');
  const [open, setOpen] = useState<boolean | null>(null);
  const isOpen = open ?? (expand || running || live || tools.length <= 2);
  // One step is one line; a heading above it would say the same thing twice.
  if (tools.length === 1) {
    return (
      <div className="steps single">
        <ToolRow t={tools[0]} root={root} defaultOpen={expand} />
      </div>
    );
  }
  const denied = tools.filter((t) => t.status === 'denied').length;
  const failed = tools.filter((t) => t.status === 'failed').length;
  const current = tools.find((t) => t.status === 'running');
  return (
    <div className="steps">
      <button className={`steps-head ${isOpen ? 'open' : ''}`} onClick={() => setOpen(!isOpen)}>
        <Icon.Chevron size={14} className="chev" />
        <span>{running && current ? `${toolLabel(current.tool, 'doing')}…` : describe(tools)}</span>
        {denied > 0 && <span className="step-bad">· {denied} denied</span>}
        {failed > 0 && <span className="step-bad">· {failed} failed</span>}
      </button>
      {isOpen && (
        <div className="steps-body">
          {tools.map((t) => (
            <ToolRow key={t.id} t={t} root={root} defaultOpen={expand} />
          ))}
        </div>
      )}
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
              <Steps tools={b.tools} root={chat.project} live={chat.busy && i === lastIndex} />
              {made.filter((a) => b.tools.some((x) => x.id === a.madeBy)).map((a) => (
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
            if (!it.text && !it.streaming) return null;
            lastAnswer = it.text;
            return (
              <div key={it.id} className="msg-ai">
                <AssistantBody text={it.text} streaming={it.streaming && chat.busy} chat={chat} />
              </div>
            );
          case 'thinking':
            return <Thinking key={it.id} item={it} live={it.streaming && chat.busy} />;
          case 'note':
            return (
              <div key={it.id} className="note">{it.source}: {it.text}</div>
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
        </div>
      )}
    </>
  );
}
