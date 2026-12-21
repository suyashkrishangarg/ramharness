// The project's Git state for the Changes panel: what is not committed yet, and the branch's
// pull request. Runs the user's own `git` and `gh`.

import { joinPath, native } from './bridge';

export interface FileChange {
  path: string;
  /** Where a renamed file was. */
  from?: string;
  state: 'added' | 'changed' | 'deleted' | 'renamed' | 'conflict';
  /** Its part of the diff, from the first `@@` on; empty for a binary file. */
  patch: string;
}

export interface Branch {
  /** Empty on a detached head. */
  name: string;
  upstream?: string;
  ahead: number;
  behind: number;
}

export interface GitState extends Branch {
  files: FileChange[];
}

export interface PullRequest {
  number: number;
  title: string;
  url: string;
  state: 'open' | 'draft' | 'merged' | 'closed';
  passed: number;
  failed: number;
  running: number;
}

/** A new file larger than this is listed without its text. */
const MAX_NEW = 200_000;
const MAX_NEW_FILES = 200;

async function run(name: 'git' | 'gh', cwd: string, args: string[]): Promise<string> {
  // A repository can name a program to run on every status; this one asks without it.
  const out = await native.tool(name, name === 'git' ? ['--literal-pathspecs', '-c', 'core.fsmonitor=false', '-c', 'core.quotepath=false', ...args] : args, cwd);
  if (out.code !== 0) throw new Error((out.stderr || out.stdout).trim() || `${name} ${args[0]} failed`);
  return out.stdout;
}

export const git = (folder: string, args: string[]) => run('git', folder, args);

const STATES: Record<string, FileChange['state']> = { A: 'added', D: 'deleted', R: 'renamed', C: 'added', U: 'conflict' };

/** Reads `git status --porcelain=v2 --branch -z`. */
export function parseStatus(text: string): GitState {
  const state: GitState = { name: '', ahead: 0, behind: 0, files: [] };
  const parts = text.split('\0');
  for (let i = 0; i < parts.length; i++) {
    const line = parts[i];
    if (line.startsWith('# branch.head ')) state.name = line.slice(14) === '(detached)' ? '' : line.slice(14);
    else if (line.startsWith('# branch.upstream ')) state.upstream = line.slice(18);
    else if (line.startsWith('# branch.ab ')) {
      const [, ahead, behind] = /\+(\d+) -(\d+)/.exec(line) ?? [];
      state.ahead = Number(ahead ?? 0);
      state.behind = Number(behind ?? 0);
    } else if (line.startsWith('? ')) state.files.push({ path: line.slice(2), state: 'added', patch: '' });
    else if (/^[12u] /.test(line)) {
      const fields = line.split(' ');
      const [kind, xy] = fields;
      const path = fields.slice(kind === '1' ? 8 : kind === '2' ? 9 : 10).join(' ');
      const letter = kind === 'u' ? 'U' : xy.replace(/\./g, '').slice(-1);
      state.files.push({
        path,
        state: STATES[letter] ?? 'changed',
        patch: '',
        ...(kind === '2' ? { from: parts[++i] } : {}),
      });
    }
  }
  return state;
}

/** Splits `git diff` output by file: the new path (the old one for a deleted file) to its hunks. */
export function splitDiff(text: string): Map<string, string> {
  const out = new Map<string, string>();
  for (const part of text.split(/^diff --git /m).slice(1)) {
    const at = part.search(/^@@/m);
    if (at < 0) continue;
    const head = part.slice(0, at);
    const name = (mark: string) => new RegExp(`^${mark} (.+?)\\t?$`, 'm').exec(head)?.[1];
    const path = [name('\\+\\+\\+'), name('---')].find((p) => p && p !== '/dev/null');
    if (path) out.set(path.replace(/^[ab]\//, ''), part.slice(at).trimEnd());
  }
  return out;
}

/** A new file as a diff that adds every line. */
function addedPatch(text: string): string {
  const lines = text.replace(/\n$/, '').split('\n');
  return [`@@ -0,0 +1,${lines.length} @@`, ...lines.map((l) => `+${l}`)].join('\n');
}

/** What is not committed in `folder`; null when it is not in a Git repository. */
export async function readGit(folder: string): Promise<GitState | null> {
  let top: string;
  try {
    top = (await run('git', folder, ['rev-parse', '--show-toplevel'])).trim();
  } catch (e) {
    if (/not a git repository/i.test((e as Error).message)) return null;
    throw e;
  }
  const hasCommit = await run('git', top, ['rev-parse', '--verify', '-q', 'HEAD']).then(() => true, () => false);
  const [status, diff] = await Promise.all([
    run('git', top, ['status', '--porcelain=v2', '--branch', '-z', '--untracked-files=all']),
    run('git', top, ['diff', '--no-color', '--no-ext-diff', '-M', ...(hasCommit ? ['HEAD'] : ['--cached'])]),
  ]);
  const state = parseStatus(status);
  const patches = splitDiff(diff);
  let read = 0;
  await Promise.all(
    state.files.map(async (f) => {
      f.patch = patches.get(f.path) ?? '';
      if (f.patch || f.state !== 'added' || ++read > MAX_NEW_FILES) return;
      const text = await native.readText(joinPath(top, f.path)).catch(() => null);
      if (text && text.length <= MAX_NEW && !text.includes('\0')) f.patch = addedPatch(text);
    }),
  );
  state.files.sort((a, b) => a.path.localeCompare(b.path));
  return state;
}

/** Commits everything that is not ignored. */
export async function commitAll(folder: string, message: string): Promise<void> {
  const top = (await run('git', folder, ['rev-parse', '--show-toplevel'])).trim();
  await run('git', top, ['add', '-A']);
  await run('git', top, ['commit', '-m', message]);
}

export async function push(folder: string, branch: Branch): Promise<void> {
  await run('git', folder, branch.upstream ? ['push'] : ['push', '-u', 'origin', branch.name]);
}

/** Starts a branch from here; what is not committed comes along. */
export async function startBranch(folder: string, name: string): Promise<void> {
  await run('git', folder, ['switch', '-c', name]);
}

/** Puts one file back to how the last commit had it; a file it did not have is deleted. */
export async function discard(folder: string, file: FileChange): Promise<void> {
  const top = (await run('git', folder, ['rev-parse', '--show-toplevel'])).trim();
  const back = file.from ?? (file.state === 'added' ? null : file.path);
  if (back) await run('git', top, ['restore', '--source=HEAD', '--staged', '--worktree', '--', back]);
  if (file.state === 'added' || file.from) {
    await run('git', top, ['rm', '-q', '--cached', '--ignore-unmatch', '--', file.path]);
    await run('git', top, ['clean', '-fq', '--', file.path]);
  }
}

interface GhCheck {
  status?: string;
  conclusion?: string;
  state?: string;
}

/** Reads `gh pr view --json number,title,url,state,isDraft,statusCheckRollup`. */
export function parsePull(json: string): PullRequest {
  const pr = JSON.parse(json) as { number: number; title: string; url: string; state: string; isDraft?: boolean; statusCheckRollup?: GhCheck[] };
  const checks = (pr.statusCheckRollup ?? []).map((c) => {
    const result = (c.conclusion || c.state || c.status || '').toUpperCase();
    if (/^(SUCCESS|NEUTRAL|SKIPPED)$/.test(result)) return 'passed';
    return /^(FAILURE|ERROR|CANCELLED|TIMED_OUT|ACTION_REQUIRED|STARTUP_FAILURE|STALE)$/.test(result) ? 'failed' : 'running';
  });
  const count = (what: string) => checks.filter((c) => c === what).length;
  const state = pr.state.toLowerCase() as PullRequest['state'];
  return {
    number: pr.number,
    title: pr.title,
    url: pr.url,
    state: state === 'open' && pr.isDraft ? 'draft' : state,
    passed: count('passed'),
    failed: count('failed'),
    running: count('running'),
  };
}

/** The branch's pull request, or null when there is none or `gh` cannot tell. */
export async function readPull(folder: string): Promise<PullRequest | null> {
  return run('gh', folder, ['pr', 'view', '--json', 'number,title,url,state,isDraft,statusCheckRollup']).then(parsePull, () => null);
}

/** Opens a pull request from the branch's commits and returns its address. */
export async function openPull(folder: string, draft: boolean): Promise<string> {
  return (await run('gh', folder, ['pr', 'create', '--fill', ...(draft ? ['--draft'] : [])])).trim();
}
