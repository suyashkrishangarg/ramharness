// Slash commands: the app's own, and the ones the engine and the project add.

import { store } from './store';

export interface Command {
  name: string;
  desc: string;
  /** Handled by the app; the rest are sent to the engine. */
  local?: boolean;
  /** The heading it is listed under. */
  group: 'Tasks' | 'Skills' | 'This chat';
}

const OWN: Command[] = ([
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
] as const).map((c) => ({ ...c, local: true, group: 'This chat' }));
export const BUILT_IN: Command[] = [
  ...OWN,
  { name: 'goal', desc: 'Keep working until this is really done. Add --check "npm test" for a test that has to pass, --for 8h for a time limit', group: 'This chat' },
  { name: 'compact', desc: 'Summarize the conversation to free context', group: 'This chat' },
];

export const isLocal = (name: string) => OWN.some((c) => c.name === name);

const known = new Map<string, Command[]>();

/** The commands of `project` as last read. */
export const knownCommands = (project: string) => known.get(project) ?? BUILT_IN;

/** Every command in `project`, read again: a plugin, a skill or a file may have added one. */
export async function commandsFor(project: string): Promise<Command[]> {
  try {
    const [tasks, skills] = await Promise.all([
      store.cliJson<{ commands: Named }>(['commands'], false, project).then((r) => r.commands),
      store.cliJson<{ skills: Named }>(['skills'], false, project).then((r) => r.skills, () => []),
    ]);
    const list = merge(tasks, skills);
    known.set(project, list);
    return list;
  } catch {
    return knownCommands(project);
  }
}

type Named = { name: string; description?: string }[];

/** What does work first, then skills, then the app's own commands, which win a clash of names. */
export function merge(tasks: Named, skills: Named): Command[] {
  const taken = new Set(BUILT_IN.map((c) => c.name));
  const from = (items: Named, group: Command['group']) =>
    items.filter((c) => !taken.has(c.name) && taken.add(c.name)).map((c) => ({ name: c.name, desc: sentence(c.description ?? ''), group }));
  return [...from(tasks, 'Tasks'), ...from(skills, 'Skills'), ...BUILT_IN];
}

/** The first sentence, with a capital. */
function sentence(text: string): string {
  const first = /^.*?[.!?](?=\s|$)/s.exec(text)?.[0] ?? text;
  return (first.charAt(0).toUpperCase() + first.slice(1)).replace(/\.$/, '');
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
