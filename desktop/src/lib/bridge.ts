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
  /** The code editors on this computer: the command and the name of each. */
  editors: () => invoke<[string, string][]>('editors'),
  openInEditor: (command: string, folder: string, file?: string) => invoke<void>('open_in_editor', { command, folder, file }),
  /** Opens Windows' voice typing for the focused text box. */
  dictate: () => invoke<void>('dictate'),
  termOpen: (cwd: string, cols: number, rows: number) => invoke<number>('term_open', { cwd, cols, rows }),
  termWrite: (id: number, text: string) => invoke<void>('term_write', { id, text }),
  termResize: (id: number, cols: number, rows: number) => invoke<void>('term_resize', { id, cols, rows }),
  termClose: (id: number) => invoke<void>('term_close', { id }),
  /** Sets the keys that open the quick question box from anywhere; '' for none. */
  quickKeys: (keys: string) => invoke<void>('quick_keys', { keys }),
  quickAsk: (text: string | null) => invoke<void>('quick_ask', { text }),
  stayInTray: (on: boolean) => invoke<void>('stay_in_tray', { on }),
  keepAwake: (on: boolean) => invoke<void>('keep_awake', { on }),
  startsAtLogin: () => invoke<boolean>('starts_at_login'),
  startAtLogin: (on: boolean) => invoke<void>('start_at_login', { on }),
  homeDir: () => invoke<string | null>('home_dir'),
  resolveEngine: (preferred?: string) => invoke<string | null>('resolve_engine', { preferred }),
  readText: (path: string) => invoke<string | null>('read_text', { path }),
  writeText: (path: string, content: string) => invoke<void>('write_text', { path, content }),
  /** Copies an added file into the chat's folder; returns its path from there. */
  keepFile: (folder: string, name: string, data: ArrayBuffer) =>
    invoke<string>('keep_file', data, { headers: { folder: encodeURIComponent(folder), name: encodeURIComponent(name) } }),
  listFiles: (root: string, limit?: number) => invoke<FileEntry[]>('list_files', { root, limit }),
  deleteSession: (root: string, sessionId: string) => invoke<void>('delete_session', { root, sessionId }),
  secretStatus: () => invoke<Record<string, boolean>>('secret_status'),
  secretSet: (name: string, value: string) => invoke<void>('secret_set', { name, value }),
  /** A provider's saved keys, each by its last four characters. */
  secretList: (name: string) => invoke<string[]>('secret_list', { name }),
  secretAdd: (name: string, value: string) => invoke<void>('secret_add', { name, value }),
  secretDrop: (name: string, at: number) => invoke<void>('secret_drop', { name, at }),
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

export function onTermData(fn: (id: number, text: string) => void): Promise<UnlistenFn> {
  return listen<[number, string]>('term-data', (e) => fn(...e.payload));
}
export function onTermExit(fn: (id: number) => void): Promise<UnlistenFn> {
  return listen<number>('term-exit', (e) => fn(e.payload));
}

export function joinPath(...parts: string[]): string {
  const sep = parts[0]?.includes('\\') ? '\\' : '/';
  return parts
    .filter(Boolean)
    .map((p, i) => (i === 0 ? p.replace(/[\\/]+$/, '') : p.replace(/^[\\/]+|[\\/]+$/g, '')))
    .join(sep);
}

/** `path` as it is on the disk; `root` counts only when `path` is relative. */
export function fullPath(root: string, path: string): string {
  return /^([a-z]:|[\\/])/i.test(path) ? path : joinPath(root, path);
}

/** `path` as seen from `root`; unchanged when it is somewhere else. */
export function relativeTo(root: string, path: string): string {
  const plain = (p: string) => p.replace(/\\/g, '/').replace(/\/+$/, '');
  const base = `${plain(root)}/`;
  const full = plain(path);
  const same = root.includes('\\') ? full.toLowerCase().startsWith(base.toLowerCase()) : full.startsWith(base);
  return root && same ? full.slice(base.length) : path;
}

/** `path` for one line of text: from `root`, else its last three parts, so that a long one
 * loses its start and not the file's name. */
export function shortPath(root: string, path: string): string {
  const seen = relativeTo(root, path);
  const parts = seen.split(/[\\/]/).filter(Boolean);
  return /^([a-z]:[\\/]|[\\/])/i.test(seen) && parts.length > 4 ? `…/${parts.slice(-3).join('/')}` : seen;
}

export function baseName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}
