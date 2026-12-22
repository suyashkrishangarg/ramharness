// Versions of a chat. Editing a sent message forks the chat before it (`session/fork`), so
// each version is a session of its own; the list shows one of them, and the message says
// "2 of 3". A side chat is a fork too, kept out of the list.

import type { SessionMeta } from './chat';

type Metas = Record<string, SessionMeta>;

export interface Branch {
  /** The chat whose message was edited: the first version of it. */
  of: string;
  /** Which message, counted from 0. */
  turn: number;
  at: number;
}

/** The session in which message `turn` of `id` was written; the ones before a fork are copies. */
function writer(meta: Metas, id: string, turn: number): string {
  const b = meta[id]?.branch;
  return b && turn < b.turn ? writer(meta, b.of, turn) : id;
}

/** Where a new edit of message `turn` in `id` belongs: beside the other versions of it. */
export function branchAt(meta: Metas, id: string, turn: number, at: number): Branch {
  const from = writer(meta, id, turn);
  const b = meta[from]?.branch;
  return { of: b?.turn === turn ? b.of : from, turn, at };
}

/** Every version of message `turn` as seen from `id`, oldest first, and which one `id` shows. */
export function versions(meta: Metas, id: string, turn: number): { ids: string[]; at: number } {
  const { of } = branchAt(meta, id, turn, 0);
  const edits = Object.entries(meta)
    .filter(([, m]) => m.branch?.of === of && m.branch.turn === turn)
    .sort(([, a], [, b]) => a.branch!.at - b.branch!.at)
    .map(([key]) => key);
  const ids = [of, ...edits];
  return { ids, at: ids.indexOf(writer(meta, id, turn)) };
}

export function root(meta: Metas, id: string): string {
  const b = meta[id]?.branch;
  return b ? root(meta, b.of) : id;
}

/** Whether the chat list shows `id`: not a side or temporary chat, and the version last looked at. */
export function isListed(meta: Metas, id: string): boolean {
  if (meta[id]?.side || meta[id]?.temporary) return false;
  const first = root(meta, id);
  return (meta[first]?.shown ?? first) === id;
}

/** `id` with its versions and side chats: what goes when the chat is deleted. */
export function family(meta: Metas, id: string): string[] {
  const first = root(meta, id);
  const all = new Set([id, first, ...Object.keys(meta).filter((k) => root(meta, k) === first)]);
  for (const [k, m] of Object.entries(meta)) if (m.side && all.has(m.side)) all.add(k);
  return [...all];
}
