// The native side (src-tauri/src/lib.rs): processes, files and the OS key store.

import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export interface CliOutput {
  code: number | null;
  stdout: string;
  stderr: string;
}

export interface FileEntry {
  path: string;
  dir: boolean;
}

export const native = {
  engineStart: (exe: string, args: string[], cwd: string | undefined, env: Record<string, string>) =>
    invoke<number>('engine_start', { exe, args, cwd, env }),
  engineSend: (id: number, line: string) => invoke<void>('engine_send', { id, line }),
  engineStop: (id: number) => invoke<void>('engine_stop', { id }),
  cli: (exe: string, args: string[], cwd: string | undefined, env: Record<string, string>) =>
    invoke<CliOutput>('cli', { exe, args, cwd, env }),
  /** Runs the user's `git` or `gh` in a folder. */
  tool: (name: 'git' | 'gh', args: string[], cwd: string) => invoke<CliOutput>('tool', { name, args, cwd }),
  homeDir: () => invoke<string | null>('home_dir'),
  resolveEngine: (preferred?: string) => invoke<string | null>('resolve_engine', { preferred }),
  readText: (path: string) => invoke<string | null>('read_text', { path }),
  writeText: (path: string, content: string) => invoke<void>('write_text', { path, content }),
  listFiles: (root: string, limit?: number) => invoke<FileEntry[]>('list_files', { root, limit }),
  deleteSession: (root: string, sessionId: string) => invoke<void>('delete_session', { root, sessionId }),
  secretStatus: () => invoke<Record<string, boolean>>('secret_status'),
  secretSet: (name: string, value: string) => invoke<void>('secret_set', { name, value }),
  /** Keeps a page the model made; returns the address its sandboxed frame loads. */
  artifactPut: (key: string, html: string, folder: string | null, network: boolean) =>
    invoke<string>('artifact_put', { key, html, folder, network }),
  launchFolder: () => invoke<string | null>('launch_folder'),
  envPresent: (names: string[]) => invoke<Record<string, boolean>>('env_present', { names }),
};

export function onEngineLine(fn: (id: number, line: string) => void): Promise<UnlistenFn> {
  return listen<{ id: number; line: string }>('engine-line', (e) => fn(e.payload.id, e.payload.line));
}
export function onEngineStderr(fn: (id: number, line: string) => void): Promise<UnlistenFn> {
  return listen<{ id: number; line: string }>('engine-stderr', (e) => fn(e.payload.id, e.payload.line));
}
export function onEngineExit(fn: (id: number) => void): Promise<UnlistenFn> {
  return listen<{ id: number }>('engine-exit', (e) => fn(e.payload.id));
}

export function joinPath(...parts: string[]): string {
  const sep = parts[0]?.includes('\\') ? '\\' : '/';
  return parts
    .filter(Boolean)
    .map((p, i) => (i === 0 ? p.replace(/[\\/]+$/, '') : p.replace(/^[\\/]+|[\\/]+$/g, '')))
    .join(sep);
}

/** `path` as seen from `root`; unchanged when it is somewhere else. */
export function relativeTo(root: string, path: string): string {
  const plain = (p: string) => p.replace(/\\/g, '/').replace(/\/+$/, '');
  const base = `${plain(root)}/`;
  const full = plain(path);
  const same = root.includes('\\') ? full.toLowerCase().startsWith(base.toLowerCase()) : full.startsWith(base);
  return root && same ? full.slice(base.length) : path;
}

export function baseName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}
