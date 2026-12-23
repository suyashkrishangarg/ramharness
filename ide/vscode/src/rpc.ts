// A JSON-RPC 2.0 client over a child process's stdin and stdout: one JSON object per line,
// as `ramharness serve --stdio` speaks it. No VS Code dependency, so it is tested with Node.

import { ChildProcessWithoutNullStreams, spawn } from 'node:child_process';
import { EventEmitter } from 'node:events';

export interface RpcError {
  code: number;
  message: string;
  data?: { kind?: string };
}

interface Pending {
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
  method: string;
}

/** Thrown for an error response; `kind` is the engine's error kind when there is one. */
export class RpcCallError extends Error {
  constructor(readonly method: string, readonly error: RpcError) {
    super(error.message);
    this.name = 'RpcCallError';
  }
  get kind(): string | undefined {
    return this.error.data?.kind;
  }
}

/**
 * Events: `notification` (method, params), `stderr` (text), `exit` (code).
 */
export class RpcClient extends EventEmitter {
  private child?: ChildProcessWithoutNullStreams;
  private nextId = 1;
  private pending = new Map<number, Pending>();
  private buffer = '';

  constructor(
    private readonly command: string,
    private readonly args: string[],
    private readonly options: { cwd?: string; env?: NodeJS.ProcessEnv } = {},
  ) {
    super();
  }

  start(): void {
    const child = spawn(this.command, this.args, {
      cwd: this.options.cwd,
      env: this.options.env ?? process.env,
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
    });
    this.child = child;
    child.stdout.setEncoding('utf8');
    child.stdout.on('data', (chunk: string) => this.onData(chunk));
    child.stderr.setEncoding('utf8');
    child.stderr.on('data', (chunk: string) => this.emit('stderr', chunk));
    child.on('error', (error) => this.failAll(error));
    child.on('exit', (code) => {
      this.failAll(new Error(`ramharness exited (code ${code})`));
      this.emit('exit', code);
    });
  }

  get running(): boolean {
    return this.child !== undefined && this.child.exitCode === null && !this.child.killed;
  }

  request<T = unknown>(method: string, params?: unknown): Promise<T> {
    const child = this.child;
    if (!child || !this.running) {
      return Promise.reject(new Error('ramharness is not running'));
    }
    const id = this.nextId++;
    const message = JSON.stringify({ jsonrpc: '2.0', id, method, params });
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, { resolve: resolve as (value: unknown) => void, reject, method });
      child.stdin.write(message + '\n', (error) => {
        if (error) {
          this.pending.delete(id);
          reject(error);
        }
      });
    });
  }

  /** Ends the process: closing stdin ends `serve --stdio` cleanly, and it is killed if it
   * has not gone after three seconds. Resolves when it has exited. */
  stop(): Promise<void> {
    const child = this.child;
    if (!child || child.exitCode !== null || child.signalCode !== null) {
      return Promise.resolve();
    }
    return new Promise<void>((resolve) => {
      child.once('exit', () => resolve());
      child.stdin.end();
      setTimeout(() => {
        if (child.exitCode === null) {
          child.kill();
        }
      }, 3000).unref();
    });
  }

  private onData(chunk: string): void {
    this.buffer += chunk;
    let newline: number;
    while ((newline = this.buffer.indexOf('\n')) >= 0) {
      const line = this.buffer.slice(0, newline).trim();
      this.buffer = this.buffer.slice(newline + 1);
      if (line) {
        this.onLine(line);
      }
    }
  }

  private onLine(line: string): void {
    let message: {
      id?: number;
      method?: string;
      params?: unknown;
      result?: unknown;
      error?: RpcError;
    };
    try {
      message = JSON.parse(line);
    } catch {
      this.emit('stderr', `unparsable line from ramharness: ${line}\n`);
      return;
    }
    if (message.method !== undefined && message.id === undefined) {
      this.emit('notification', message.method, message.params);
      return;
    }
    if (typeof message.id === 'number') {
      const pending = this.pending.get(message.id);
      if (!pending) {
        return;
      }
      this.pending.delete(message.id);
      if (message.error) {
        pending.reject(new RpcCallError(pending.method, message.error));
      } else {
        pending.resolve(message.result);
      }
    }
  }

  private failAll(error: Error): void {
    for (const pending of this.pending.values()) {
      pending.reject(error);
    }
    this.pending.clear();
  }
}
