// The app's own keys: what each does, its usual keys, and how a key press is written down. The
// user can change them (settings `shortcuts`); what they do is in App.tsx.

import { isMod } from './platform';

export const SHORTCUTS = {
  new: { label: 'New chat', keys: 'Ctrl+N' },
  temporary: { label: 'New temporary chat', keys: 'Ctrl+Shift+I' },
  search: { label: 'Search chats and commands', keys: 'Ctrl+K' },
  settings: { label: 'Settings', keys: 'Ctrl+,' },
  sidebar: { label: 'Show or hide the sidebar', keys: 'Ctrl+B' },
  open: { label: 'Open a project folder', keys: 'Ctrl+O' },
  panel: { label: 'Show or hide the panel', keys: 'Ctrl+J' },
  terminal: { label: 'Terminal', keys: 'Ctrl+`' },
  side: { label: 'Ask on the side', keys: 'Ctrl+;' },
  changes: { label: 'Changes panel', keys: 'Ctrl+Shift+E' },
  files: { label: 'Files panel', keys: 'Ctrl+Shift+F' },
  find: { label: 'Find in the chat', keys: 'Ctrl+F' },
} as const;
export type ShortcutId = keyof typeof SHORTCUTS;
/** Keys the user chose, by action; '' is off. */
export type Overrides = Partial<Record<ShortcutId, string>>;
export const IDS = Object.keys(SHORTCUTS) as ShortcutId[];

/** Keys that already mean something in the text box, in the app or in the system. */
const TAKEN = new Set(['Ctrl+C', 'Ctrl+V', 'Ctrl+X', 'Ctrl+A', 'Ctrl+Z', 'Ctrl+Y', 'Ctrl+Shift+Z', 'Ctrl+Enter', 'Ctrl+U', 'Ctrl+R', 'Ctrl+=', 'Ctrl++', 'Ctrl+-', 'Ctrl+0', 'Alt+Y', 'Alt+N', 'Alt+F4', 'Alt+ArrowLeft', 'Alt+ArrowRight']);

type Press = Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'metaKey' | 'altKey' | 'shiftKey'>;

/** A key press as `Ctrl+Shift+E`; null while only Ctrl, Alt or Shift is down. */
export function pressed(e: Press, mac?: boolean): string | null {
  if (['Control', 'Meta', 'Alt', 'Shift', 'AltGraph', 'Dead'].includes(e.key)) return null;
  const key = e.key === ' ' ? 'Space' : e.key.length === 1 ? e.key.toUpperCase() : e.key;
  return [isMod(e, mac) && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', key].filter(Boolean).join('+');
}

export function keysOf(id: ShortcutId, chosen: Overrides): string {
  return chosen[id] ?? SHORTCUTS[id].keys;
}

export function actionFor(combo: string, chosen: Overrides): ShortcutId | undefined {
  return IDS.find((id) => keysOf(id, chosen) === combo);
}

/** Why `combo` cannot be the keys for `id`; empty when it can. */
export function refusal(id: ShortcutId, combo: string, chosen: Overrides): string {
  if (!/^(Ctrl|Alt)\+/.test(combo) && !/^F([1-9]|1[0-2])$/.test(combo)) return 'Start with Ctrl or Alt, so typing still works.';
  if (TAKEN.has(combo)) return 'These keys already do something else.';
  const other = actionFor(combo, chosen);
  return other && other !== id ? `Already used for “${SHORTCUTS[other].label}”.` : '';
}
