// Turns the engine's durable events into the items the chat panel shows. Pure: no VS Code
// and no I/O, so it is tested with Node.

export type Item =
  | { kind: 'user'; text: string }
  | { kind: 'assistant'; id: string; text: string }
  | { kind: 'tool'; callId: string; tool: string; summary: string; status: 'running' | 'done' | 'failed' | 'denied'; output: string }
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

/** One line that says what a tool call does: its path, command or pattern. */
export function summarize(tool: string, args: unknown): string {
  let value: Record<string, unknown> = {};
  if (typeof args === 'string') {
    try {
      value = JSON.parse(args);
    } catch {
      return args.slice(0, 120);
    }
  } else if (args && typeof args === 'object') {
    value = args as Record<string, unknown>;
  }
  for (const key of ['command', 'path', 'file_path', 'pattern', 'query', 'url', 'action', 'description']) {
    if (typeof value[key] === 'string' && value[key]) {
      const text = (value[key] as string).replace(/\s+/g, ' ');
      return text.length > 120 ? text.slice(0, 117) + '...' : text;
    }
  }
  return tool;
}

export class Transcript {
  readonly items: Item[] = [];
  private lastSeq = 0;

  /** The last event applied. */
  get seq(): number {
    return this.lastSeq;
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
    switch (event.kind) {
      case 'turn.started':
        this.items.push({ kind: 'user', text: str(p.prompt) });
        return true;
      case 'item.started':
        if (p.item_type === undefined || p.item_type === 'message' || p.item_type === 'agent_message') {
          this.assistant(str(p.item_id));
        }
        return true;
      case 'item.delta':
        this.assistant(str(p.item_id)).text += str(p.delta);
        return true;
      case 'item.completed': {
        const item = this.assistant(str(p.item_id));
        if (typeof p.text === 'string' && p.text) {
          item.text = p.text;
        }
        return true;
      }
      case 'tool.started':
        this.items.push({
          kind: 'tool',
          callId: str(p.call_id),
          tool: str(p.tool),
          summary: summarize(str(p.tool), p.arguments),
          status: 'running',
          output: '',
        });
        return true;
      case 'tool.completed':
      case 'tool.failed':
      case 'tool.denied': {
        let item = this.items.find(
          (it): it is Extract<Item, { kind: 'tool' }> => it.kind === 'tool' && it.callId === str(p.call_id),
        );
        if (!item) {
          // A denied call never starts: the policy stops it before it runs.
          item = { kind: 'tool', callId: str(p.call_id), tool: str(p.tool), summary: str(p.tool), status: 'running', output: '' };
          this.items.push(item);
        }
        item.status = event.kind === 'tool.completed' ? 'done' : event.kind === 'tool.failed' ? 'failed' : 'denied';
        const output = str(p.output);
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
          const hasIt = this.items.some((it) => it.kind === 'assistant' && it.text.trim() === message.trim());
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

  private assistant(id: string): Extract<Item, { kind: 'assistant' }> {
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
