import { Suspense, lazy, useEffect, useRef, useState } from 'react';
import { hasParts, splitParts } from '../lib/genui';
import { type Item } from '../lib/transcript';
import { diffStats } from '../lib/transcript';
import { relativeTo } from '../lib/bridge';
import type { Chat } from '../lib/store';
import { store } from '../lib/store';
import { splitFiles } from '../lib/attach';
import { modelName } from '../lib/models';
import { ArtifactCard, InlineDiagram } from './Artifacts';
import { CopyButton, DiffView, Markdown, confirmAction, formatDuration, formatTokens } from './common';
import * as Icon from './icons';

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

const VERBS: [RegExp, string, string, string][] = [
  [/^(read|view|notebook_read)/, 'Read', 'file', 'Reading'],
  [/^(edit|apply_patch|notebook_edit|multi_edit)/, 'Edited', 'file', 'Editing'],
  [/^write/, 'Wrote', 'file', 'Writing'],
  [/^(shell|bash|pwsh|powershell|exec)/, 'Ran', 'command', 'Running'],
  [/^(grep|glob|search|find|list)/, 'Searched', 'time', 'Searching'],
  [/^web_fetch/, 'Fetched', 'page', 'Fetching'],
  [/^web_search/, 'Searched the web', '', 'Searching the web'],
  [/^todo/, 'Updated the plan', '', 'Updating the plan'],
  [/^ask_user/, 'Asked you', '', 'Asking you'],
  [/^(agent|subagent|spawn)/, 'Delegated', 'task', 'Delegating'],
];

function describe(tools: ToolItem[]): string {
  const counts = new Map<string, { verb: string; noun: string; n: number }>();
  for (const t of tools) {
    const hit = VERBS.find(([re]) => re.test(t.tool));
    const verb = hit ? hit[1] : `Used ${t.tool}`;
    const noun = hit ? hit[2] : '';
    const c = counts.get(verb) ?? { verb, noun, n: 0 };
    c.n++;
    counts.set(verb, c);
  }
  const parts = [...counts.values()].map(({ verb, noun, n }) =>
    noun ? `${verb} ${n} ${noun}${n === 1 ? '' : noun === 'search' ? 'es' : 's'}` : n > 1 ? `${verb} ×${n}` : verb,
  );
  const s = parts.join(', ');
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/** What one call did, or is doing, in a word: "Wrote", "Writing". */
function toolLabel(tool: string, running = false): string {
  if (tool.startsWith('mcp__')) return tool.split('__').slice(1).join(' · ');
  const hit = VERBS.find(([re]) => re.test(tool));
  if (hit) return running ? hit[3] : hit[1];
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
        <span className="name">{toolLabel(t.tool, t.status === 'running')}</span>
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

/** What you said: files as chips, and a very long message folded. */
function Bubble({ text: prompt, pending }: { text: string; pending?: boolean }) {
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
  const bad = tools.filter((t) => t.status === 'denied' || t.status === 'failed').length;
  const current = tools.find((t) => t.status === 'running');
  return (
    <div className="steps">
      <button className={`steps-head ${isOpen ? 'open' : ''}`} onClick={() => setOpen(!isOpen)}>
        <Icon.Chevron size={14} className="chev" />
        <span>{running && current ? `${toolLabel(current.tool, true)}…` : describe(tools)}</span>
        {bad > 0 && <span className="step-bad">· {bad} failed</span>}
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
export function explainError(text: string): { title: string; fix?: 'keys' | 'models' | 'engine' } {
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
      <div style={{ display: 'flex', gap: 10, alignItems: 'flex-start' }}>
        <span style={{ flex: 1 }}>{title}</span>
        {fix && (
          <button className="btn sm" onClick={() => store.openSettings(fix)}>
            {fix === 'keys' ? 'API keys' : fix === 'models' ? 'Models' : 'Engine'}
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

function TurnEnd({ item, chat, prompt, answer }: { item: Extract<Item, { kind: 'turnEnd' }>; chat: Chat; prompt?: string; answer?: string }) {
  const stats = store.settings.showTurnStats;
  const u = item.usage;
  return (
    <div className="turn-end">
      {stats && item.durationMs !== undefined && <span>{item.status === 'cancelled' ? 'Stopped after' : 'Worked for'} {formatDuration(item.durationMs)}</span>}
      {stats && u?.total_tokens ? (
        <>
          <span className="sep">·</span>
          <span title={`${u.input_tokens ?? 0} in · ${u.output_tokens ?? 0} out · ${u.cached_input_tokens ?? 0} cached`}>{formatTokens(u.total_tokens)} tokens</span>
        </>
      ) : null}
      {stats && item.model && (
        <>
          <span className="sep">·</span>
          <span title={item.model}>{modelName(item.model)}</span>
        </>
      )}
      <span className="acts">
        {answer && <CopyButton text={answer} title="Copy answer" />}
        {prompt && !chat.busy && (
          <button className="icon-btn sm" title="Send again" onClick={() => void store.send(chat, prompt)}>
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
    </div>
  );
}

function lastTurnEnd(items: Item[]): Item | undefined {
  for (let i = items.length - 1; i >= 0; i--) if (items[i].kind === 'turnEnd') return items[i];
  return undefined;
}

export function Thread({ chat, onEdit }: { chat: Chat; onEdit: (text: string) => void }) {
  const t = chat.transcript;
  const list = blocks(t.items);
  let lastPrompt = '';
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
            lastPrompt = it.text;
            lastAnswer = '';
            return (
              <div key={it.id} className="msg-wrap">
                <div className="msg-user">
                  <div>
                    {it.images && (
                      <div className="imgs">
                        {it.images.map((src, n) => (
                          <img key={n} src={src} alt="Attached" />
                        ))}
                      </div>
                    )}
                    <Bubble text={it.text} pending={it.pending} />
                    {it.steer && (
                      <div className="bubble-note">
                        {it.pending ? 'Sending: read at the next step' : it.unread ? 'Not read: the turn stopped first' : 'Sent while it worked'}
                      </div>
                    )}
                  </div>
                </div>
                <div className="msg-actions user-actions">
                  <CopyButton text={it.text} />
                  <button className="icon-btn sm" title="Edit and send again" onClick={() => onEdit(it.text)}>
                    <Icon.Pencil size={14} />
                  </button>
                  {it.unread && !chat.busy && (
                    <button className="icon-btn sm" title="Send it now" onClick={() => void store.send(chat, it.text)}>
                      <Icon.ArrowUp size={14} />
                    </button>
                  )}
                </div>
              </div>
            );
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
              <div key={it.id} className="note">
                <span className="bar" />
                <span>
                  {it.source}: {it.text}
                </span>
              </div>
            );
          case 'status':
            return it.tone === 'error' ? <ErrorLine key={it.id} text={it.text} /> : (
              <div key={it.id} className="status-line info">
                {it.text}
              </div>
            );
          case 'turnEnd':
            return (
              <div key={it.id}>
                <TurnEnd item={it} chat={chat} prompt={lastPrompt} answer={lastAnswer} />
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
                    <span className="hint">Leaves plan mode and lets the agent make the changes. Or reply to change the plan.</span>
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
            <Icon.Mark size={18} />
          </span>
          <span>{chat.approvals.length ? 'Waiting for your approval' : chat.questions.length ? 'Waiting for your answer' : t.activity || 'Thinking'}</span>
        </div>
      )}
    </>
  );
}
