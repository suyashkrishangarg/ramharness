// Lists the engine prints as JSON: models, slash commands and skills.

import { execFile } from 'node:child_process';

export interface Setting {
  name: string;
  choices?: string[];
}

export interface Provider {
  name: string;
  title?: string;
  configured: boolean;
  default_model?: string;
  error?: string;
  models: { id: string; name?: string }[];
  settings?: Setting[];
}

export interface Command {
  name: string;
  description: string;
}

export function cliJson<T>(command: string, args: string[], cwd: string): Promise<T> {
  return new Promise((resolve, reject) => {
    execFile(command, args, { cwd, windowsHide: true, maxBuffer: 32 * 1024 * 1024 }, (error, stdout, stderr) => {
      try {
        resolve(JSON.parse(stdout) as T);
      } catch {
        reject(new Error(stderr.trim() || error?.message || `\`${command} ${args.join(' ')}\` printed no list`));
      }
    });
  });
}

/** Saves a provider key where the terminal and the desktop app find it too. It goes through a pipe:
 * a command line can be read by other programs. */
export function addKey(command: string, provider: string, key: string): Promise<void> {
  return new Promise((resolve, reject) => {
    const child = execFile(command, ['keys', 'add', provider], { windowsHide: true }, (error, _stdout, stderr) =>
      error ? reject(new Error(stderr.trim() || error.message)) : resolve(),
    );
    child.stdin?.on('error', () => {});
    child.stdin?.end(`${key}\n`);
  });
}

export const keyProviders = (command: string, cwd: string): Promise<{ provider: string; saved: string[] }[]> =>
  cliJson<{ keys: { provider: string; saved: string[] }[] }>(command, ['keys', '--json'], cwd).then((r) => r.keys);

export const models = (command: string, cwd: string): Promise<Provider[]> =>
  cliJson<{ providers: Provider[] }>(command, ['models', '--json'], cwd).then((r) => r.providers.filter((p) => p.configured));

/** Commands first, then skills; a command wins a clash of names. */
export async function commands(command: string, cwd: string): Promise<Command[]> {
  const [own, skills] = await Promise.all([
    cliJson<{ commands: Command[] }>(command, ['commands', '--json'], cwd).then((r) => r.commands, () => []),
    cliJson<{ skills: Command[] }>(command, ['skills', '--json'], cwd).then((r) => r.skills, () => []),
  ]);
  const seen = new Set<string>();
  return [...own, ...skills]
    .filter((c) => !seen.has(c.name) && seen.add(c.name))
    .map(({ name, description }) => ({ name, description }));
}
