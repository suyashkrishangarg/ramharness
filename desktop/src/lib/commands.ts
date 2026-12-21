// Slash commands: the app's own, and the ones the engine and the project add.

import { store } from './store';

export interface Command {
  name: string;
  desc: string;
  /** Handled by the app; the rest are sent to the engine. */
  local?: boolean;
}

const OWN: Command[] = [
  { name: 'clear', desc: 'Start a new chat' },
  { name: 'model', desc: 'Switch the model' },
  { name: 'effort', desc: 'How long the model thinks: off, low, medium, high, max or auto' },
  { name: 'temperature', desc: 'How varied the replies are: 0 to 2, or auto' },
  { name: 'set', desc: 'Any setting the model takes, like top_p 0.9' },
  { name: 'plan', desc: 'Toggle plan mode' },
  { name: 'mode', desc: 'Change what the agent may do' },
  { name: 'cost', desc: 'Tokens used in this chat' },
  { name: 'add-dir', desc: 'Let this chat use another folder' },
  { name: 'btw', desc: 'Ask on the side, without adding to the chat' },
  { name: 'export', desc: 'Save this chat as Markdown' },
  { name: 'settings', desc: 'Open settings' },
  { name: 'help', desc: 'Keyboard shortcuts and help' },
].map((c) => ({ ...c, local: true }));
export const BUILT_IN: Command[] = [...OWN, { name: 'compact', desc: 'Summarize the conversation to free context' }];

export const isLocal = (name: string) => OWN.some((c) => c.name === name);

const known = new Map<string, Command[]>();

/** Every command in `project`; the app's own win a clash of names. */
export async function commandsFor(project: string): Promise<Command[]> {
  const cached = known.get(project);
  if (cached) return cached;
  try {
    const res = await store.cliJson<{ commands: { name: string; description?: string }[] }>(['commands']);
    const own = new Set(BUILT_IN.map((c) => c.name));
    const list = [...BUILT_IN, ...res.commands.filter((c) => !own.has(c.name)).map((c) => ({ name: c.name, desc: c.description ?? '' }))];
    known.set(project, list);
    return list;
  } catch {
    return BUILT_IN;
  }
}

/** How well `needle` matches: whole runs first, near the end of a path best; below 0 is no match. */
export function fuzzy(hay: string, needle: string): number {
  if (!needle) return 1;
  const h = hay.toLowerCase();
  const n = needle.toLowerCase();
  const at = h.indexOf(n);
  if (at >= 0) return 1000 - at - h.length * 0.01 + (h.endsWith(n) ? 50 : 0) + (h.lastIndexOf('/') < at ? 100 : 0);
  let j = 0;
  for (let i = 0; i < h.length && j < n.length; i++) if (h[i] === n[j]) j++;
  return j === n.length ? 10 - h.length * 0.01 : -1;
}

/** The best matches, best first. */
export function rank<T>(list: T[], needle: string, name: (item: T) => string, max = 12): T[] {
  return list
    .map((item) => ({ item, score: fuzzy(name(item), needle) }))
    .filter((x) => x.score >= 0)
    .sort((a, b) => b.score - a.score)
    .slice(0, max)
    .map((x) => x.item);
}
