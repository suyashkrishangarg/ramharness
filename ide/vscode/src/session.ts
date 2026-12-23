// One ramharness session over `serve --stdio`: prompts, steering, cancel, approvals and the
// agent's questions. No VS Code dependency, so it is tested with Node.

import { EventEmitter } from 'node:events';
import { RpcCallError, RpcClient } from './rpc';
import { EngineEvent, Item, ToolChange, Transcript, extractChange, isShell } from './transcript';

export interface SessionOptions {
  /** The ramharness executable. */
  command: string;
  /** The workspace folder. */
  workspace: string;
  provider?: string;
  model?: string;
  permissionMode?: string;
  /** The user trusts the folder: without it the engine refuses every command there. */
  trusted?: boolean;
  extraArgs?: string[];
  env?: NodeJS.ProcessEnv;
}

export interface Approval {
  id: number;
  tool: string;
  summary: string;
  /** What the model says the call is for; may be empty. */
  purpose: string;
  /** Why it is asked about, in the engine's words; may be empty. */
  reason: string;
  shell: boolean;
  change?: ToolChange;
}

/** What the engine asks, taken apart: its summary is "what (reason)". */
export function approvalOf(params: Record<string, unknown>): Approval {
  const tool = String(params.tool ?? '');
  const args = params.arguments as { description?: unknown } | null | undefined;
  const text = String(params.summary ?? '');
  const parts = /^([\s\S]*?)\s*\(([^()]*)\)\s*$/.exec(text);
  const what = parts ? parts[1] : text;
  const shell = isShell(tool);
  return {
    id: Number(params.approval_id),
    tool,
    summary: shell ? what.replace(/^run\s+`([\s\S]*)`$/, '$1') : what,
    purpose: String(args?.description ?? ''),
    reason: parts ? parts[2] : '',
    shell,
    change: extractChange(tool, args),
  };
}

export interface Question {
  id: number;
  questions: {
    question: string;
    header?: string;
    options: { label: string; description?: string }[];
    multiSelect?: boolean;
  }[];
}

/** The `serve` command line for these options. */
export function serveArgs(options: SessionOptions): string[] {
  // The mode can change during a chat, up to full access.
  const args = ['serve', '--stdio', '--workspace', options.workspace, '--any-permission-mode'];
  if (options.trusted) args.push('--trust-workspace');
  if (options.provider) args.push('--provider', options.provider);
  if (options.model) args.push('--model', options.model);
  if (options.permissionMode) args.push('--permission-mode', options.permissionMode);
  return args.concat(options.extraArgs ?? []);
}

/**
 * Events: `changed` (the transcript or the running state changed), `approval` (Approval),
 * `question` (Question), `resolved` (the id of an answered one), `log` (text from the engine's stderr), `exit` (code).
 */
export class AgentSession extends EventEmitter {
  readonly transcript = new Transcript();
  sessionId = '';
  private rpc: RpcClient;
  private turns = 0;
  private queue: string[] = [];

  constructor(readonly options: SessionOptions) {
    super();
    this.rpc = new RpcClient(options.command, serveArgs(options), {
      cwd: options.workspace,
      env: options.env,
    });
    this.rpc.on('notification', (method: string, params: Record<string, unknown>) =>
      this.onNotification(method, params),
    );
    this.rpc.on('stderr', (text: string) => this.emit('log', text));
    this.rpc.on('exit', (code: number | null) => this.emit('exit', code));
  }

  get running(): boolean {
    return this.turns > 0;
  }

  get activity(): string {
    return this.transcript.activity;
  }

  get items(): readonly Item[] {
    return this.transcript.items;
  }

  /**
   * Undoes one turn's file changes: the engine restores the checkpoint taken before the turn first
   * changed a file (`session/rewind`, ADR 0011) and tells the model on its next turn. It runs in the
   * open session, so no second process touches its log. Resolves with a short summary.
   */
  async undo(checkpoint: string): Promise<string> {
    if (this.running) throw new Error('Wait for the turn to finish, or interrupt it, before undoing.');
    const result = await this.rpc.request<{ applied?: boolean; noop?: boolean; warnings?: string[] }>('session/rewind', {
      session_id: this.sessionId,
      checkpoint: Number(checkpoint),
      apply: true,
    });
    this.transcript.markUndone(checkpoint);
    this.emit('changed');
    const warnings = (result.warnings ?? []).join(' ');
    const done = result.noop ? 'The files were already as they were before that turn.' : 'Files restored to before that turn.';
    return warnings ? `${done} ${warnings}` : done;
  }

  /** Starts the engine and a session; `resume` reopens an earlier session by id. */
  async start(resume?: string): Promise<void> {
    this.rpc.start();
    await this.rpc.request('initialize', {});
    if (resume) {
      const result = await this.rpc.request<{ session_id: string }>('session/resume', { session_id: resume });
      this.sessionId = result.session_id;
      await this.catchUp();
    } else {
      const result = await this.rpc.request<{ session_id: string }>('session/start', {});
      this.sessionId = result.session_id;
    }
    // Approval requests and the agent's questions reach attached clients only.
    await this.rpc.request('session/attach', { session_id: this.sessionId, client_id: 'vscode' });
  }

  /**
   * Sends what the user typed. While a turn runs it steers that turn; when the turn has just
   * ended and refuses it, it is sent as the next prompt instead, so nothing is lost.
   */
  async send(text: string): Promise<void> {
    const message = text.trim();
    if (!message) return;
    if (this.running && !message.startsWith('/')) {
      try {
        await this.rpc.request('session/steer', { session_id: this.sessionId, message });
        this.transcript.pendingSteer(message);
        this.emit('changed');
        return;
      } catch (error) {
        if (!(error instanceof RpcCallError)) throw error;
        // The turn ended before it could read it: send it as a prompt.
      }
    }
    if (this.running) {
      this.queue.push(message);
      return;
    }
    await this.prompt(message);
  }

  async cancel(): Promise<void> {
    if (this.running) {
      this.queue = [];
      await this.rpc.request('session/cancel', { session_id: this.sessionId });
    }
  }

  /** `provider:model` answers from the next step on. */
  async setModel(model: string): Promise<void> {
    await this.rpc.request('session/model', { session_id: this.sessionId, model, confirm: true });
  }

  async setMode(permissionMode: string, plan: boolean): Promise<void> {
    await this.rpc.request('session/mode', { session_id: this.sessionId, permission_mode: permissionMode || 'sandbox-only', plan });
  }

  async setEffort(effort: string): Promise<void> {
    await this.rpc.request('session/settings', { session_id: this.sessionId, ...(effort && { effort }) });
  }

  async resolveApproval(id: number, approve: boolean): Promise<void> {
    await this.rpc.request('approval/resolve', {
      approval_id: id,
      decision: approve ? 'approve' : 'deny',
    });
  }

  /** Answers a question: each question's text to the chosen label (or labels), or declines. */
  async answer(id: number, answers: Record<string, string | string[]> | undefined): Promise<void> {
    await this.rpc.request('approval/resolve', {
      approval_id: id,
      decision: answers ? 'approve' : 'deny',
      arguments: answers ? { answers } : undefined,
    });
  }

  /** Ends the session and the engine; resolves when the engine has exited. */
  async dispose(): Promise<void> {
    if (this.sessionId && this.rpc.running) {
      await this.rpc.request('session/end', { session_id: this.sessionId }).catch(() => undefined);
    }
    await this.rpc.stop();
  }

  private async prompt(message: string): Promise<void> {
    this.turns++;
    this.emit('changed');
    try {
      await this.rpc.request('session/prompt', { session_id: this.sessionId, prompt: message });
    } catch (error) {
      const text = error instanceof Error ? error.message : String(error);
      this.transcript.items.push({ kind: 'status', text, error: true });
    } finally {
      this.turns--;
      // Events the notifications may have missed (a client that attached late).
      await this.catchUp().catch(() => undefined);
      this.emit('changed');
    }
    const next = this.queue.shift();
    if (next !== undefined) {
      await this.prompt(next);
    }
  }

  private async catchUp(): Promise<void> {
    const result = await this.rpc.request<{ events: EngineEvent[] }>('session/events', {
      session_id: this.sessionId,
      since: this.transcript.seq + 1,
    });
    for (const event of result.events ?? []) {
      this.transcript.apply(event);
    }
  }

  private onNotification(method: string, params: Record<string, unknown>): void {
    switch (method) {
      case 'event': {
        if (params.session_id !== this.sessionId) return;
        if (this.transcript.apply(params.event as EngineEvent)) this.emit('changed');
        return;
      }
      case 'approval/request':
        if (params.session_id !== this.sessionId) return;
        this.emit('approval', approvalOf(params));
        return;
      case 'ask/question':
        if (params.session_id !== this.sessionId) return;
        this.emit('question', {
          id: Number(params.question_id),
          questions: (params.questions as Question['questions']) ?? [],
        } satisfies Question);
        return;
      case 'approval/resolved':
        this.emit('resolved', Number(params.approval_id));
        return;
      case 'session/mode':
        // An approved plan ends plan mode.
        if (params.session_id === this.sessionId) this.emit('plan', params.plan === true);
        return;
      default:
        return;
    }
  }
}
