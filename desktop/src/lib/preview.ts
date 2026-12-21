import type { Item } from './transcript';

const LOCAL = /\bhttps?:\/\/(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1?\])(?::\d+)?(?:\/[^\s"'`<>)\]]*)?/g;

/** Addresses on this computer that commands and answers mentioned, latest first. */
export function localUrls(items: Item[], text = ''): string[] {
  const texts = [text, ...items.map((it) => (it.kind === 'tool' ? it.output : it.kind === 'assistant' ? it.text : ''))];
  const found = texts.flatMap((t) => t.match(LOCAL) ?? []).map((u) => u.replace(/\/\/(0\.0\.0\.0|\[::1?\])/, '//localhost').replace(/[.,;:]+$/, ''));
  return [...new Set(found.reverse())].slice(0, 6);
}
