// A chat in its own Git worktree: a second checkout of the project on a branch of its own, so
// chats can change the same project at once.

import { baseName, joinPath } from './bridge';
import { git } from './git';

/** A few words of the first message, as a branch can be called. */
export function slug(text: string): string {
  const words = text.toLowerCase().normalize('NFKD').replace(/[^a-z0-9\s-]/g, '').split(/[\s-]+/).filter(Boolean);
  return words.slice(0, 5).join('-').slice(0, 40).replace(/-$/, '') || 'chat';
}

export const isRepo = (folder: string) => git(folder, ['rev-parse', '--verify', '-q', 'HEAD']).then(() => true, () => false);

/** Checks the last commit out again under `root` and returns the same folder in there. */
export async function addWorktree(project: string, root: string, text: string): Promise<string> {
  const name = `${slug(text)}-${Math.random().toString(36).slice(2, 6)}`;
  const inside = (await git(project, ['rev-parse', '--show-prefix'])).trim();
  const path = joinPath(root, `${baseName(project)}-${name}`);
  await git(project, ['worktree', 'add', '-q', '-b', `chat/${name}`, path, 'HEAD']);
  return inside ? joinPath(path, ...inside.split('/').filter(Boolean)) : path;
}

/** Removes a worktree and its branch. Git refuses, and this throws, when changes would be lost;
 * a branch with commits that are nowhere else stays. */
export async function removeWorktree(project: string, folder: string): Promise<void> {
  const top = (await git(folder, ['rev-parse', '--show-toplevel'])).trim();
  const branch = (await git(folder, ['branch', '--show-current'])).trim();
  await git(project, ['worktree', 'remove', top]);
  if (branch.startsWith('chat/')) await git(project, ['branch', '-d', branch]).catch(() => undefined);
}
