// Turns the engine's durable events into the items the chat panel shows. Pure: no VS Code
// and no I/O, so it is tested with Node.

export type ToolChange =
  | { kind: 'edit'; path: string; oldString: string; newString: string; replaceAll?: boolean }
  | { kind: 'write'; path: string; content: string }
  | { kind: 'patch'; patch: string };

export type Item =
  | { kind: 'user'; text: string; /** What went with it from the editor. */ from?: string; checkpoint?: string; undone?: boolean }
  | { kind: 'assistant'; id: string; text: string }
  | {
      kind: 'tool';
      callId: string;
      tool: string;
      summary: string;
      status: 'running' | 'done' | 'failed' | 'denied';
      output: string;
      change?: ToolChange;
      /** The whole command, when `summary` says what it is for. */
      command?: string;
    }
  | { kind: 'note'; source: string; text: string; pending?: boolean }
  | { kind: 'status'; text: string; error: boolean };

export interface EngineEvent {
  seq: number;
  kind: string;
  payload: Record<string, unknown>;
}

const OUTPUT_LIMIT = 4000;
const STEER_PREFIX = '[the user, while you worked] ';

function str(value: unknown): string {
  return typeof value === 'string' ? value : value === undefined || value === null ? '' : JSON.stringify(value);
}

function parseArgs(args: unknown): Record<string, unknown> | undefined {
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

/** A tool's output without the lines the engine adds for the model: `[meter] step …`, and how a
 * command ended when it ended well. */
export function plainOutput(output: string): string {
  return output
    .replace(/^\[meter\][^\n]*$/gm, '')
    .replace(/^exit=0 duration=\d+ms backend=\S+(\n|$)/, '')
    .replace(/^exit=(-?\d+) duration=\d+ms backend=\S+/, 'Exit code $1')
    .trimEnd();
}

/** Extracts structured diff data for file-mutating tool calls. */
export function extractChange(tool: string, args: unknown): ToolChange | undefined {
  const value = parseArgs(args);
  if (!value) return undefined;
  if (tool === 'edit' && typeof value.path === 'string' && typeof value.old_string === 'string' && typeof value.new_string === 'string') {
    return {
      kind: 'edit',
      path: value.path,
      oldString: value.old_string,
      newString: value.new_string,
      replaceAll: value.replace_all === true,
    };
  }
  if (tool === 'write' && typeof value.path === 'string' && typeof value.content === 'string') {
    return { kind: 'write', path: value.path, content: value.content };
  }
  if (tool === 'apply_patch' && typeof value.patch === 'string') {
    return { kind: 'patch', patch: value.patch };
  }
  return undefined;
}

export const isShell = (tool: string): boolean => /^(shell|bash|pwsh|powershell|exec)/.test(tool);

// Matches the tool's name; what it does, what it did, and what it was not allowed to do.
const VERBS: [RegExp, string, string, string][] = [
  [/^(read|view|notebook_read)/, 'Reading', 'Read', 'read'],
  [/^(edit|apply_patch|notebook_edit|multi_edit)/, 'Editing', 'Edited', 'edit'],
  [/^write/, 'Writing', 'Wrote', 'write'],
  [/^(shell|bash|pwsh|powershell|exec)/, 'Running', 'Ran', 'run'],
  [/^web_search/, 'Searching the web', 'Searched the web', 'search the web'],
  [/^web_fetch/, 'Opening', 'Opened', 'open'],
  [/^(grep|glob|search|find|list)/, 'Searching', 'Searched', 'search'],
  [/^task/, 'Asking a subagent', 'Asked a subagent', 'ask a subagent'],
];

/** A tool call in words: "Reading", then "Read". */
export function verb(tool: string, status: 'running' | 'done' | 'failed' | 'denied'): string {
  const name = tool.replace(/^mcp__/, '').replace(/_+/g, ' ');
  const [, now, done, plain] = VERBS.find(([like]) => like.test(tool)) ?? [null, `Using ${name}`, `Used ${name}`, `use ${name}`];
  return status === 'running' ? now : status === 'denied' ? `Not allowed to ${plain}` : done;
}

/** One line that says what a tool call does: its path, command or pattern. */
export function summarize(tool: string, args: unknown): string {
  const value = parseArgs(args);
  if (!value) {
    return typeof args === 'string' ? args.slice(0, 120) : tool;
  }
  if (typeof value.pattern === 'string' && value.pattern) {
    const places = [value.path, value.include].filter((place) => typeof place === 'string' && place && place !== '.');
    return [value.pattern, ...(places.length ? ['in', places.join(', ')] : [])].join(' ').slice(0, 120);
  }
  for (const key of ['command', 'path', 'file_path', 'query', 'url', 'action', 'description']) {
    if (typeof value[key] === 'string' && value[key]) {
      const text = (value[key] as string).replace(/\s+/g, ' ');
      return text.length > 120 ? text.slice(0, 117) + '...' : text;
    }
  }
  return tool;
}

/** The editor's part of a message (see `activeContextBlock`), as a label, and the user's own words. */
export function withoutContext(prompt: string): { text: string; from?: string } {
  const hit = /^\[Active file: (.+?) \(cursor line \d+\)\]\n\n/.exec(prompt) ?? /^\[Active editor context: (.+?)\]\n```[^\n]*\n[\s\S]*?\n```\n\n/.exec(prompt);
  return hit ? { text: prompt.slice(hit[0].length), from: hit[1] } : { text: prompt };
}

/** What to say when a reply did not end on its own (`finish_reason` on `model.call`). */
export function cutShort(finishReason: unknown): string | undefined {
  switch (finishReason) {
    case 'length':
    case 'max_tokens':
      return 'The reply was cut short: the model reached its output limit. Ask it to continue.';
    case 'repetition':
      return 'The reply was stopped: the model was repeating itself.';
    case 'content_filter':
      return "The provider's content filter stopped the reply.";
    default:
      return undefined;
  }
}

function toolItem(callId: string, tool: string, args: unknown): Extract<Item, { kind: 'tool' }> {
  const value = isShell(tool) ? parseArgs(args) : undefined;
  const purpose = str(value?.description).trim();
  return {
    kind: 'tool',
    callId,
    tool,
    summary: purpose || (args === undefined ? tool : summarize(tool, args)),
    status: 'running',
    output: '',
    change: extractChange(tool, args),
    ...(purpose && { command: str(value?.command) }),
  };
}

export class Transcript {
  readonly items: Item[] = [];
  /** See `activityOf`. */
  activity = '';
  private lastSeq = 0;
  /** What the newest step asked for, by call: a refused call is logged without its arguments. */
  private asked = new Map<string, unknown>();

  /** The last event applied. */
  get seq(): number {
    return this.lastSeq;
  }

  /** Marks a turn whose file changes were undone, so its Undo button goes away. */
  markUndone(checkpoint: string): void {
    for (const it of this.items) {
      if (it.kind === 'user' && it.checkpoint === checkpoint) it.undone = true;
    }
  }

  /** A steering message sent but not read yet; the agent's note replaces it when read. */
  pendingSteer(text: string): void {
    this.items.push({ kind: 'note', source: 'steer', text, pending: true });
  }

  /** Applies one event; returns false when it was already seen or is not shown. */
  apply(event: EngineEvent): boolean {
    if (event.seq <= this.lastSeq) {
      return false;
    }
    this.lastSeq = event.seq;
    const p = event.payload ?? {};
    const before = this.activity;
    this.activity = activityOf(event.kind, p);
    return this.show(event, p) || this.activity !== before;
  }

  private show(event: EngineEvent, p: Record<string, unknown>): boolean {
    switch (event.kind) {
      case 'model.call': {
        const calls = (Array.isArray(p.tool_calls) ? p.tool_calls : []) as { id?: string; arguments?: unknown }[];
        this.asked = new Map(calls.map((call) => [str(call.id), call.arguments]));
        const notice = cutShort(p.finish_reason);
        if (!notice) return false;
        this.items.push({ kind: 'status', text: notice, error: false });
        return true;
      }
      case 'turn.started':
        this.items.push({ kind: 'user', ...withoutContext(str(p.typed ?? p.prompt)) });
        return true;
      case 'checkpoint.created': {
        // The workspace was snapshotted before this turn's first change: the turn can be undone.
        const id = p.checkpoint_id;
        const turn = [...this.items].reverse().find((it): it is Extract<Item, { kind: 'user' }> => it.kind === 'user');
        if (turn && (typeof id === 'number' || typeof id === 'string')) turn.checkpoint = String(id);
        return true;
      }
      case 'item.started':
        if (p.item_type === undefined || p.item_type === 'message' || p.item_type === 'agent_message') {
          this.assistant(p);
        }
        return true;
      case 'item.delta':
        this.assistant(p).text += str(p.delta);
        return true;
      case 'item.completed': {
        const item = this.assistant(p);
        if (typeof p.text === 'string' && p.text) {
          item.text = p.text;
        }
        return true;
      }
      case 'tool.started':
        this.items.push(toolItem(str(p.call_id), str(p.tool), p.arguments));
        return true;
      case 'tool.completed':
      case 'tool.failed':
      case 'tool.denied':
      case 'tool.interrupted': {
        if (!p.call_id) return false;
        let item = this.items.find(
          (it): it is Extract<Item, { kind: 'tool' }> => it.kind === 'tool' && it.callId === str(p.call_id),
        );
        if (!item) {
          // A denied call never starts: the policy stops it before it runs.
          item = toolItem(str(p.call_id), str(p.tool), this.asked.get(str(p.call_id)));
          this.items.push(item);
        }
        item.status = event.kind === 'tool.completed' ? 'done' : event.kind === 'tool.denied' ? 'denied' : 'failed';
        const output = plainOutput(str(p.output ?? p.error ?? p.reason));
        item.output = output.length > OUTPUT_LIMIT ? output.slice(0, OUTPUT_LIMIT) + '\n...' : output;
        return true;
      }
      case 'context.note': {
        const source = str(p.source);
        const message = str(p.message);
        if (source === 'steer') {
          for (const line of message.split('\n')) {
            const text = line.startsWith(STEER_PREFIX) ? line.slice(STEER_PREFIX.length) : line;
            const pending = this.items.findIndex(
              (it) => it.kind === 'note' && it.pending === true && it.text === text,
            );
            if (pending >= 0) this.items.splice(pending, 1);
            this.items.push({ kind: 'note', source, text });
          }
          return true;
        }
        this.items.push({ kind: 'note', source, text: message });
        return true;
      }
      case 'turn.completed': {
        const message = str(p.message);
        const last = this.items[this.items.length - 1];
        // A reply that did not stream still shows.
        if (message && !(last && last.kind === 'assistant' && last.text.trim() === message.trim())) {
          const turn = this.items.map((it) => it.kind).lastIndexOf('user');
          const hasIt = this.items.slice(turn + 1).some((it) => it.kind === 'assistant' && it.text.trim() === message.trim());
          if (!hasIt) {
            this.items.push({ kind: 'assistant', id: `final-${event.seq}`, text: message });
          }
        }
        return true;
      }
      case 'turn.failed':
        this.items.push({ kind: 'status', text: `Turn failed: ${str(p.error) || str(p.reason)}`, error: true });
        return true;
      case 'turn.cancelled':
        this.items.push({ kind: 'status', text: 'Interrupted.', error: false });
        return true;
      default:
        return false;
    }
  }

  /** The reply an event is about. Item ids start again with every turn. */
  private assistant(p: Record<string, unknown>): Extract<Item, { kind: 'assistant' }> {
    const id = `${str(p.turn_id)}/${str(p.item_id)}`;
    const found = this.items.find(
      (it): it is Extract<Item, { kind: 'assistant' }> => it.kind === 'assistant' && it.id === id,
    );
    if (found) {
      return found;
    }
    const item = { kind: 'assistant' as const, id, text: '' };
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
