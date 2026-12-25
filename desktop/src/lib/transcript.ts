// Turns the engine's durable events into what the chat shows. Pure, so it is unit tested.
//
// Event shapes: engine/crates/ram-events/src/lib.rs (kinds) and the session logs.
// `item_id` repeats in every turn (`msg-1`), so assistant text is keyed by turn and item.

export type ToolChange =
  | { kind: 'edit'; path: string; oldString: string; newString: string }
  | { kind: 'write'; path: string; content: string }
  | { kind: 'patch'; patch: string };

export type ToolStatus = 'running' | 'done' | 'failed' | 'denied' | 'interrupted';

export interface Todo {
  content: string;
  status: string;
}

/** The last call of the newest turn that was denied because the folder is not trusted. */
export function blockedByTrust(items: Item[]): string | null {
  for (let i = items.length - 1; i >= 0 && items[i].kind !== 'user'; i--) {
    const it = items[i];
    if (it.kind === 'tool' && it.status === 'denied' && it.output.includes('need an explicit trust decision')) return it.id;
  }
  return null;
}

/** The last command of the newest turn that failed because the sandbox keeps commands offline. */
export function blockedOffline(items: Item[]): string | null {
  for (let i = items.length - 1; i >= 0 && items[i].kind !== 'user'; i--) {
    const it = items[i];
    if (it.kind === 'tool' && it.offline) return it.id;
  }
  return null;
}

/** What to say when a reply did not end on its own (`finish_reason` on `model.call`). */
export function cutShort(finishReason: unknown): string | null {
  switch (finishReason) {
    case 'length':
    case 'max_tokens':
      return 'The reply was cut short: the model reached its output limit. Ask it to continue.';
    case 'repetition':
      return 'The reply was stopped: the model was repeating itself.';
    case 'content_filter':
      return "The provider's content filter stopped the reply.";
    default:
      return null;
  }
}

export type Item =
  | {
      kind: 'user';
      id: string;
      text: string;
      turnId?: string;
      /** The number of the event that started its turn: where a fork cuts. */
      seq?: number;
      /** Sent while a turn ran; the agent reads it at its next step. */
      steer?: boolean;
      /** A steer the agent has not read yet. */
      pending?: boolean;
      /** The turn was stopped before the agent read it: it was never answered. */
      unread?: boolean;
      /** The engine never got it, so nothing ran. */
      unsent?: boolean;
      images?: string[];
    }
  | { kind: 'thinking'; id: string; text: string; streaming: boolean; startedAt?: number; endedAt?: number }
  | { kind: 'assistant'; id: string; text: string; streaming: boolean; turnId?: string }
  | {
      kind: 'tool';
      id: string;
      callId: string;
      tool: string;
      args: Record<string, unknown> | undefined;
      summary: string;
      status: ToolStatus;
      output: string;
      change?: ToolChange;
      /** The sandbox kept this command off the internet. */
      offline?: boolean;
      startedAt?: number;
      endedAt?: number;
    }
  | { kind: 'note'; id: string; source: string; text: string }
  | { kind: 'status'; id: string; text: string; tone: 'error' | 'info' }
  | {
      kind: 'turnEnd';
      id: string;
      turnId: string;
      status: 'completed' | 'failed' | 'cancelled';
      durationMs?: number;
      usage?: Usage;
      model?: string;
      checkpoint?: string;
    };

export interface Usage {
  input_tokens?: number;
  output_tokens?: number;
  total_tokens?: number;
  cached_input_tokens?: number;
}

export interface EngineEvent {
  seq: number;
  kind: string;
  payload: Record<string, unknown>;
  recorded_at_ms?: number;
}

const OUTPUT_LIMIT = 20000;
const SHOWN_NOTES = new Set(['team', 'monitor', 'jobs']);
/** What a teammate wrote, as the engine words it for the model. */
const MATE_NOTE = /^\[message from ([^\]]+)\] (?:\[idle; its final reply\] )?([^]*)$/;
const MATE_SPLIT = /\n\n(?=\[message from )/;
/** What a goal still misses, without the words that send the model back to work. */
const GOAL_NOTE = /^\[goal\] (Not done yet\. [^]*?)(?:\n\nGo on until it is: [^]*)?$/;
const STEER_PREFIX = '[the user, while you worked] ';
const STEER_SPLIT = /\n(?=\[the user, while you worked\] )/;

export function str(value: unknown): string {
  if (typeof value === 'string') return value;
  if (value === undefined || value === null) return '';
  return JSON.stringify(value);
}

export function parseArgs(args: unknown): Record<string, unknown> | undefined {
  if (typeof args === 'string') {
    try {
      const parsed = JSON.parse(args);
      return parsed && typeof parsed === 'object' ? (parsed as Record<string, unknown>) : undefined;
    } catch {
      return undefined;
    }
  }
  return args && typeof args === 'object' ? (args as Record<string, unknown>) : undefined;
}

export function extractChange(tool: string, value: Record<string, unknown> | undefined): ToolChange | undefined {
  if (!value) return undefined;
  const path = typeof value.path === 'string' ? value.path : typeof value.file_path === 'string' ? value.file_path : '';
  if (tool === 'edit' && typeof value.old_string === 'string' && typeof value.new_string === 'string') {
    return { kind: 'edit', path, oldString: value.old_string, newString: value.new_string };
  }
  if (tool === 'write' && typeof value.content === 'string') {
    return { kind: 'write', path, content: value.content };
  }
  if (tool === 'apply_patch' && typeof value.patch === 'string') {
    return { kind: 'patch', patch: value.patch };
  }
  return undefined;
}

/** One line saying what a tool call does: its path, command or pattern. `short` writes a path. */
export function summarize(tool: string, value: Record<string, unknown> | undefined, short = (path: string) => path): string {
  if (!value) return '';
  if (tool === 'browser') return browserStep(value);
  const path = typeof value.path === 'string' ? short(value.path) : '';
  if (tool === 'list_dir' && path === '.') return 'this folder';
  if (typeof value.pattern === 'string' && value.pattern) {
    const where = [path === '.' ? '' : path, typeof value.include === 'string' ? value.include : ''].filter(Boolean).join(', ');
    return clip(`“${clip(value.pattern, 80)}”${where && ` in ${where}`}`);
  }
  if (tool === 'read' && path && (typeof value.offset === 'number' || typeof value.limit === 'number')) {
    const from = Math.max(Number(value.offset) || 1, 1);
    return clip(`${path}, ${typeof value.limit === 'number' ? `lines ${from} to ${from + value.limit - 1}` : `from line ${from}`}`);
  }
  for (const key of ['command', 'path', 'file_path', 'pattern', 'query', 'url', 'name', 'action', 'description', 'prompt']) {
    const v = value[key];
    if (typeof v === 'string' && v) return clip(key.endsWith('path') ? short(v) : v);
  }
  return '';
}

const BROWSER_STEPS: Record<string, string> = {
  open: 'opened', read: 'read the page', click: 'clicked', type: 'typed', choose: 'chose', key: 'pressed', scroll: 'scrolled',
  back: 'went back', tab: 'changed the tab', look: 'took a picture', upload: 'uploaded', hand_over: 'handed over to you',
};

/** One step in the browser. The number of a button means nothing to a person, so it is left out. */
function browserStep(value: Record<string, unknown>): string {
  const text = (key: string) => (typeof value[key] === 'string' ? (value[key] as string) : '');
  const step = BROWSER_STEPS[text('action')] ?? '';
  const what = text('order') || text('url').replace(/^https?:\/\/(www\.)?/, '') || text('find') || text('text');
  return clip(`${step}${what && ` ${what}`}`);
}

function clip(text: string, most = 160): string {
  const line = text.replace(/\s+/g, ' ').trim();
  return line.length > most ? line.slice(0, most - 3) + '…' : line;
}

/** A tool's output without the lines the engine adds for the model: `[meter] step …`, and how a
 * command ended when it ended well. */
export function plainOutput(output: string): string {
  return output
    .replace(/^\[meter\][^\n]*$/gm, '')
    .replace(/^exit=0 duration=\d+ms backend=\S+(\n|$)/, '')
    .replace(/^exit=(-?\d+) duration=\d+ms backend=\S+/, 'Exit code $1')
    .trimEnd();
}

export class Transcript {
  items: Item[] = [];
  /** Highest sequence number applied. */
  lastSeq = -1;
  /** Events reach a client by two routes (the prompt's stream and the attach
   * broadcast) and may arrive out of order, so dedupe by number, not by max. */
  private seen = new Set<number>();
  /** Input tokens of the last model call: the context in use. */
  contextTokens = 0;
  totalTokens = 0;
  model = '';
  /** Settings the model refused on its last call (`temperature`, `effort`). */
  ignored: string[] = [];
  /** Pictures of the prompt about to start; the log does not repeat them. */
  nextImages: string[] = [];
  todos: Todo[] = [];
  running = false;
  /** See `activityOf`. */
  activity = '';
  turnStartedAt = 0;
  /** How long the running turn waited for the user, and when its last event was. */
  private waited = 0;
  private lastAt = 0;
  /** When the current model step began, for how long it thought. */
  private stepAt = 0;
  /** What each call of the last model step asked for: a call that is denied, or that the
   * engine answers itself, never sends `tool.started`. */
  private asked = new Map<string, unknown>();
  private turnStart = new Map<string, number>();
  private turnModel = new Map<string, string>();
  private turnCached = new Map<string, number>();
  private turnCheckpoint = new Map<string, string>();
  private n = 0;

  get title(): string {
    const first = this.items.find((it) => it.kind === 'user');
    return first ? first.text : '';
  }

  /** Files written or edited in this session, newest last, with their changes. */
  changes(): { path: string; changes: ToolChange[] }[] {
    const map = new Map<string, ToolChange[]>();
    for (const it of this.items) {
      if (it.kind !== 'tool' || !it.change || it.status !== 'done') continue;
      const path = it.change.kind === 'patch' ? patchPaths(it.change.patch).join(', ') || 'patch' : it.change.path;
      const list = map.get(path) ?? [];
      list.push(it.change);
      map.delete(path);
      map.set(path, list);
    }
    return [...map.entries()].map(([path, changes]) => ({ path, changes }));
  }

  /** The messages that started a turn, in order. */
  prompts(): Extract<Item, { kind: 'user' }>[] {
    return this.items.filter((it): it is Extract<Item, { kind: 'user' }> => it.kind === 'user' && it.seq !== undefined);
  }

  pendingSteer(text: string): void {
    this.items.push({ kind: 'user', id: this.id(), text, steer: true, pending: true });
  }

  /** A message that could not be sent: the words stay, to send again. */
  pushUnsent(text: string, images: string[]): void {
    this.items.push({ kind: 'user', id: this.id(), text, images: images.length ? images : undefined, unsent: true });
  }

  /** Takes an unsent message out, with the error under it. */
  dropUnsent(id: string): void {
    const at = this.items.findIndex((it) => it.id === id);
    if (at >= 0) this.items.splice(at, this.items[at + 1]?.kind === 'status' ? 2 : 1);
  }

  pushStatus(text: string, tone: 'error' | 'info' = 'error'): void {
    this.items.push({ kind: 'status', id: this.id(), text, tone });
  }

  /** Applies one event; false when already seen or not shown. */
  apply(event: EngineEvent): boolean {
    if (typeof event.seq === 'number') {
      if (this.seen.has(event.seq)) return false;
      this.seen.add(event.seq);
      if (event.seq > this.lastSeq) this.lastSeq = event.seq;
    }
    const p = event.payload ?? {};
    this.activity = activityOf(event.kind, p);
    const turnId = str(p.turn_id);
    const at = event.recorded_at_ms;
    this.countWait(event.kind, p, at);
    switch (event.kind) {
      case 'turn.started':
        this.running = true;
        this.waited = 0;
        this.turnStartedAt = at ?? Date.now();
        if (turnId) this.turnStart.set(turnId, this.turnStartedAt);
        this.stepAt = this.turnStartedAt;
        this.closeStreaming();
        this.items.push({
          kind: 'user',
          id: this.id(),
          text: str(p.typed ?? p.prompt),
          turnId,
          seq: event.seq,
          ...(this.nextImages.length ? { images: this.nextImages } : {}),
        });
        this.nextImages = [];
        return true;
      case 'item.started':
        if (p.item_type === undefined || p.item_type === 'message' || p.item_type === 'agent_message') {
          this.assistant(turnId, str(p.item_id));
        }
        return true;
      case 'reasoning.delta': {
        const last = this.items[this.items.length - 1];
        if (last?.kind === 'thinking' && last.streaming) {
          last.text += str(p.delta);
          last.endedAt = at;
        } else {
          this.closeStreaming();
          this.items.push({ kind: 'thinking', id: this.id(), text: str(p.delta), streaming: true, startedAt: this.stepAt || at, endedAt: at });
        }
        return true;
      }
      case 'model.retry':
        return true;
      case 'tool.input':
        this.closeThinking(at);
        return true;
      case 'item.delta':
        this.assistant(turnId, str(p.item_id)).text += str(p.delta);
        return true;
      case 'item.completed': {
        const item = this.assistant(turnId, str(p.item_id));
        if (typeof p.text === 'string' && p.text) item.text = p.text;
        item.streaming = false;
        return true;
      }
      case 'tool.started': {
        this.closeStreaming();
        this.stepAt = 0;
        const tool = str(p.tool);
        const args = parseArgs(p.arguments);
        const early = this.items.find(
          (it): it is Extract<Item, { kind: 'tool' }> => it.kind === 'tool' && it.callId === str(p.call_id),
        );
        if (early) {
          // Its end arrived first.
          early.args = args;
          early.summary = summarize(tool, args);
          early.change = extractChange(tool, args);
          early.startedAt = at;
          return true;
        }
        this.items.push({
          kind: 'tool',
          id: this.id(),
          callId: str(p.call_id),
          tool,
          args,
          summary: summarize(tool, args),
          status: 'running',
          output: '',
          change: extractChange(tool, args),
          startedAt: at,
        });
        if (tool === 'todo_write' && args && Array.isArray(args.todos)) {
          this.todos = (args.todos as Record<string, unknown>[]).map((t) => ({
            content: str(t.content ?? t.title ?? t.text),
            status: str(t.status) || 'pending',
          }));
        }
        return true;
      }
      case 'tool.completed':
      case 'tool.failed':
      case 'tool.denied':
      case 'tool.interrupted': {
        const callId = str(p.call_id);
        // A crash also closes the reply that was being written; that is no step.
        if (!callId && !p.tool) return false;
        let item = this.items.find(
          (it): it is Extract<Item, { kind: 'tool' }> => it.kind === 'tool' && it.callId === callId,
        );
        if (!item) {
          const tool = str(p.tool);
          const args = parseArgs(p.arguments ?? this.asked.get(callId));
          item = {
            kind: 'tool',
            id: this.id(),
            callId,
            tool,
            args,
            summary: summarize(tool, args),
            status: 'running',
            output: '',
            startedAt: at,
          };
          this.items.push(item);
        }
        item.status =
          event.kind === 'tool.completed'
            ? 'done'
            : event.kind === 'tool.failed'
              ? 'failed'
              : event.kind === 'tool.denied'
                ? 'denied'
                : 'interrupted';
        const output = plainOutput(str(p.output ?? p.error ?? p.reason));
        // Looked for before the output is cut to size.
        if (output.includes('The sandbox of this session keeps commands off the internet')) item.offline = true;
        item.output = output.length > OUTPUT_LIMIT ? output.slice(0, OUTPUT_LIMIT) + '\n…' : output;
        item.endedAt = at;
        this.stepAt = at ?? 0;
        return true;
      }
      case 'model.call': {
        const calls = (Array.isArray(p.tool_calls) ? p.tool_calls : []) as { id?: string; arguments?: unknown }[];
        this.asked = new Map(calls.map((call) => [str(call.id), call.arguments]));
        if (typeof p.model === 'string') {
          this.model = p.model;
          if (turnId) this.turnModel.set(turnId, p.model);
        }
        const usage = (p.usage ?? {}) as Usage;
        if (typeof usage.input_tokens === 'number') this.contextTokens = usage.input_tokens;
        const settings = p.settings as { ignored?: string[] } | undefined;
        this.ignored = settings?.ignored ?? [];
        this.closeThinking(at);
        // The log keeps it beside `usage`.
        if (typeof p.cached_input_tokens === 'number') this.turnCached.set(turnId, (this.turnCached.get(turnId) ?? 0) + p.cached_input_tokens);
        if (typeof usage.total_tokens === 'number') this.totalTokens += usage.total_tokens;
        const notice = cutShort(p.finish_reason);
        if (notice) this.items.push({ kind: 'status', id: this.id(), text: notice, tone: 'info' });
        return true;
      }
      case 'checkpoint.created':
        if (turnId) this.turnCheckpoint.set(turnId, str(p.checkpoint_id ?? p.id ?? p.checkpoint));
        return false;
      case 'context.note': {
        const source = str(p.source);
        const message = str(p.message);
        if (source === 'steer') {
          // One message per prefix; a message may itself hold several lines.
          for (const part of message.split(STEER_SPLIT)) {
            const text = part.startsWith(STEER_PREFIX) ? part.slice(STEER_PREFIX.length) : part;
            const at = this.items.findIndex((it) => it.kind === 'user' && it.pending === true && it.text === text);
            if (at >= 0) this.items.splice(at, 1);
            this.closeStreaming();
            this.items.push({ kind: 'user', id: this.id(), text, steer: true });
          }
          return true;
        }
        // Most notes are the harness talking to the model (mode changes,
        // mentions, command output); only these are news for a person.
        if (source === 'paste' && message.includes('not attached')) {
          this.items.push({ kind: 'status', id: this.id(), text: 'This model does not take images, so it did not get yours. If you know it does, turn on "Images for every model" in Settings, Permissions.', tone: 'info' });
          return true;
        }
        const missing = source === 'goal' ? GOAL_NOTE.exec(message)?.[1] : undefined;
        if (missing) {
          this.items.push({ kind: 'note', id: this.id(), source, text: missing });
          return true;
        }
        if (!SHOWN_NOTES.has(source)) return false;
        for (const part of message.split(MATE_SPLIT)) {
          const [, name, text] = MATE_NOTE.exec(part) ?? [];
          this.items.push({ kind: 'note', id: this.id(), source: name ?? source, text: text ?? part });
        }
        return true;
      }
      case 'system.notice': {
        const text = str(p.message ?? p.notice ?? p.text);
        if (text) this.items.push({ kind: 'status', id: this.id(), text, tone: 'info' });
        return !!text;
      }
      case 'turn.completed': {
        const message = str(p.message);
        if (message) {
          // The message can be several texts of the turn put together.
          let left = message;
          for (const it of this.items) {
            if (it.kind === 'assistant' && it.turnId === turnId && it.text.trim()) left = left.replace(it.text.trim(), () => '');
          }
          if (left.trim()) {
            const last = this.items[this.items.length - 1];
            if (!(last && last.kind === 'assistant' && last.text.trim() === message.trim())) {
              this.items.push({ kind: 'assistant', id: this.id(), text: message, streaming: false, turnId });
            }
          }
        }
        this.endTurn(turnId, 'completed', at, p.usage as Usage | undefined);
        return true;
      }
      case 'context.reduced':
        // Clearing old tool outputs is housekeeping; a summary changes what the model remembers.
        if (str(p.reduction) !== 'summary') return false;
        this.items.push({ kind: 'status', id: this.id(), text: 'This chat got long, so the earlier part was summarized for the model. You still see all of it.', tone: 'info' });
        return true;
      case 'turn.failed': {
        const reason = str(p.error) || str(p.reason) || 'unknown error';
        this.items.push({ kind: 'status', id: this.id(), text: reason, tone: 'error' });
        this.endTurn(turnId, 'failed', at, p.usage as Usage | undefined);
        return true;
      }
      case 'turn.cancelled':
      case 'turn.interrupted':
        this.endTurn(turnId, 'cancelled', at, p.usage as Usage | undefined);
        return true;
      default:
        return false;
    }
  }

  /** Adds up the time in which nothing ran because the user had to answer: up to the decision
   * about a call, or the length of a question, which is a call of its own. */
  private countWait(kind: string, p: Record<string, unknown>, at?: number): void {
    if (at === undefined) return;
    const running = this.items.filter((it): it is Extract<Item, { kind: 'tool' }> => it.kind === 'tool' && it.status === 'running');
    const decided = kind === 'policy.decision' && !running.length && /^(approved|denied)$/.test(str(p.decision));
    const answered = kind.startsWith('tool.') && running.some((it) => it.callId === str(p.call_id) && /^(ask_user|exit_plan_mode)/.test(it.tool));
    if (this.lastAt && (decided || answered)) this.waited += at - this.lastAt;
    this.lastAt = at;
  }

  private endTurn(turnId: string, status: 'completed' | 'failed' | 'cancelled', at?: number, usage?: Usage): void {
    this.running = false;
    this.closeStreaming();
    for (const it of this.items) {
      if (it.kind === 'tool' && it.status === 'running') it.status = 'interrupted';
      if (it.kind === 'user' && it.pending) {
        // The engine drops what a stopped turn did not read; the words stay here.
        it.pending = false;
        it.unread = true;
      }
    }
    const start = this.turnStart.get(turnId);
    this.items.push({
      kind: 'turnEnd',
      id: this.id(),
      turnId,
      status,
      durationMs: start !== undefined && at !== undefined ? Math.max(0, at - start - this.waited) : undefined,
      usage: usage && { ...usage, cached_input_tokens: this.turnCached.get(turnId) ?? 0 },
      model: this.turnModel.get(turnId),
      checkpoint: this.turnCheckpoint.get(turnId),
    });
  }

  private closeStreaming(): void {
    for (const it of this.items) if (it.kind === 'assistant' || it.kind === 'thinking') it.streaming = false;
  }

  /** The model answered: what it thought is complete. */
  private closeThinking(at?: number): void {
    for (const it of this.items) {
      if (it.kind !== 'thinking' || !it.streaming) continue;
      it.streaming = false;
      it.endedAt ??= at;
    }
  }

  private id(): string {
    return `i${++this.n}`;
  }

  private assistant(turnId: string, itemId: string): Extract<Item, { kind: 'assistant' }> {
    const key = `${turnId}/${itemId}`;
    const found = this.items.find(
      (it): it is Extract<Item, { kind: 'assistant' }> => it.kind === 'assistant' && it.id === key,
    );
    if (found) return found;
    const item = { kind: 'assistant' as const, id: key, text: '', streaming: true, turnId };
    this.items.push(item);
    return item;
  }
}

/** What the model is doing between events you can see: it thinks, or it is still writing a
 * long tool call (`tool.input`). Empty when an event showed the outcome. */
export function activityOf(kind: string, p: Record<string, unknown>): string {
  if (kind === 'reasoning.delta') return 'Thinking';
  if (kind === 'model.retry') {
    const why = p.limited ? 'The provider asks to wait (too many requests)' : 'The provider did not answer';
    return `${why}. Trying again${Number(p.wait_secs) > 0 ? ` in ${p.wait_secs} s` : ''} (${p.attempt} of ${p.attempts})`;
  }
  if (kind !== 'tool.input') return '';
  const tool = str(p.tool);
  const target = str(p.target);
  const size = Number(p.bytes) >= 1024 ? ` (${Math.round(Number(p.bytes) / 1024)} KB)` : '';
  if (/^(write|edit|multi_edit|apply_patch|notebook_edit)/.test(tool)) return `Writing ${target || 'a change'}${size}`;
  return `Preparing ${tool.replace(/_/g, ' ')}`;
}

export function patchPaths(patch: string): string[] {
  const out: string[] = [];
  for (const line of patch.split('\n')) {
    const m = /^\*\*\* (?:Update|Add|Delete) File: (.+)$/.exec(line.trim());
    if (m) out.push(m[1].trim());
  }
  return out;
}

export interface DiffLine {
  type: 'add' | 'del' | 'ctx' | 'hunk' | 'file';
  text: string;
}

/** The lines of a text; the newline that ends it does not start another. */
function linesOf(text: string): string[] {
  return text ? text.replace(/\r?\n$/, '').split('\n') : [];
}

/** A displayable diff for a change. Edits show removed then added lines. */
export function diffLines(change: ToolChange): DiffLine[] {
  if (change.kind === 'edit') {
    return lineDiff(linesOf(change.oldString), linesOf(change.newString));
  }
  if (change.kind === 'write') {
    return linesOf(change.content).map((text) => ({ type: 'add' as const, text }));
  }
  const out: DiffLine[] = [];
  for (const line of change.patch.split('\n')) {
    if (/^\*\*\* (Begin|End) Patch/.test(line)) continue;
    if (line.startsWith('*** ')) out.push({ type: 'file', text: line.slice(4) });
    else if (line.startsWith('@@')) out.push({ type: 'hunk', text: line });
    else if (line.startsWith('+')) out.push({ type: 'add', text: line.slice(1) });
    else if (line.startsWith('-')) out.push({ type: 'del', text: line.slice(1) });
    else out.push({ type: 'ctx', text: line.startsWith(' ') ? line.slice(1) : line });
  }
  return out;
}

/** A small LCS line diff, good for the sizes an edit tool sends. */
export function lineDiff(a: string[], b: string[]): DiffLine[] {
  if (a.length * b.length > 250000) {
    return [...a.map((text) => ({ type: 'del' as const, text })), ...b.map((text) => ({ type: 'add' as const, text }))];
  }
  const m = a.length;
  const n = b.length;
  const dp: number[][] = Array.from({ length: m + 1 }, () => new Array<number>(n + 1).fill(0));
  for (let i = m - 1; i >= 0; i--)
    for (let j = n - 1; j >= 0; j--) dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
  const out: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (a[i] === b[j]) {
      out.push({ type: 'ctx', text: a[i] });
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) out.push({ type: 'del', text: a[i++] });
    else out.push({ type: 'add', text: b[j++] });
  }
  while (i < m) out.push({ type: 'del', text: a[i++] });
  while (j < n) out.push({ type: 'add', text: b[j++] });
  return out;
}

export function diffStats(change: ToolChange): { add: number; del: number } {
  let add = 0;
  let del = 0;
  for (const l of diffLines(change)) {
    if (l.type === 'add') add++;
    else if (l.type === 'del') del++;
  }
  return { add, del };
}
