// A JSON-RPC 2.0 client of one `ramharness serve --stdio` process, one per project.

import { native, onEngineExit, onEngineLine, onEngineStderr } from './bridge';

export class RpcError extends Error {
  constructor(
    readonly method: string,
    message: string,
    readonly code?: number,
    readonly kind?: string,
  ) {
    super(message);
  }
}

type Notification = (method: string, params: Record<string, unknown>) => void;

const engines = new Map<number, Engine>();
let routing: Promise<void> | undefined;

function route(): Promise<void> {
  routing ??= (async () => {
    await onEngineLine((id, line) => engines.get(id)?.onLine(line));
    await onEngineStderr((id, line) => engines.get(id)?.onStderr(line));
    await onEngineExit((id) => engines.get(id)?.handleExit());
  })();
  return routing;
}

export interface EngineLaunch {
  exe: string;
  workspace: string;
  args: string[];
  env: Record<string, string>;
}

export class Engine {
  private nextId = 1;
  private pending = new Map<number, { resolve: (v: unknown) => void; reject: (e: Error) => void; method: string }>();
  private listeners = new Set<Notification>();
  private exitListeners = new Set<() => void>();
  readonly stderr: string[] = [];
  alive = true;

  private constructor(
    readonly pid: number,
    readonly launch: EngineLaunch,
  ) {}

  static async start(launch: EngineLaunch): Promise<Engine> {
    await route();
    const pid = await native.engineStart(
      launch.exe,
      ['serve', '--stdio', '--workspace', launch.workspace, ...launch.args],
      launch.workspace,
      launch.env,
    );
    const engine = new Engine(pid, launch);
    engines.set(pid, engine);
    await engine.request('initialize', {}).catch((err: Error) => {
      throw new RpcError('initialize', `The engine could not start.\n${err.message}`);
    });
    return engine;
  }

  request<T = unknown>(method: string, params?: unknown): Promise<T> {
    if (!this.alive) return Promise.reject(new RpcError(method, 'The engine is not running.'));
    const id = this.nextId++;
    const line = JSON.stringify({ jsonrpc: '2.0', id, method, params: params ?? {} });
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, { resolve: resolve as (v: unknown) => void, reject, method });
      native.engineSend(this.pid, line).catch((err) => {
        this.pending.delete(id);
        reject(new RpcError(method, String(err)));
      });
    });
  }

  on(fn: Notification): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  onExit(fn: () => void): () => void {
    this.exitListeners.add(fn);
    return () => this.exitListeners.delete(fn);
  }

  handleExit(): void {
    if (!this.alive) return;
    this.alive = false;
    engines.delete(this.pid);
    for (const p of this.pending.values()) p.reject(new RpcError(p.method, this.lastError() || 'The engine stopped.'));
    this.pending.clear();
    for (const l of this.exitListeners) l();
  }

  lastError(): string {
    // The reason comes first, hints on usage after it.
    const at = this.stderr.findLastIndex((line) => /^(error|ramharness): /.test(line));
    return this.stderr.slice(at < 0 ? -6 : at).slice(0, 12).join('\n').trim();
  }

  async stop(): Promise<void> {
    this.alive = false;
    engines.delete(this.pid);
    await native.engineStop(this.pid).catch(() => undefined);
  }

  onStderr(line: string): void {
    this.stderr.push(line);
    if (this.stderr.length > 400) this.stderr.splice(0, 100);
  }

  onLine(line: string): void {
    let msg: { id?: number; method?: string; params?: Record<string, unknown>; result?: unknown; error?: { code?: number; message?: string; data?: { kind?: string } } };
    try {
      msg = JSON.parse(line);
    } catch {
      this.onStderr(line);
      return;
    }
    if (msg.method !== undefined && msg.id === undefined) {
      for (const l of this.listeners) l(msg.method, msg.params ?? {});
      return;
    }
    if (typeof msg.id !== 'number') return;
    const p = this.pending.get(msg.id);
    if (!p) return;
    this.pending.delete(msg.id);
    if (msg.error) p.reject(new RpcError(p.method, msg.error.message ?? 'request failed', msg.error.code, msg.error.data?.kind));
    else p.resolve(msg.result);
  }
}
