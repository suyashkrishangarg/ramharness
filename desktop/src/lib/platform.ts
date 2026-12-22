// What differs between a Mac and other computers in the interface: the command key, and how
// keys are written.

const agent = typeof navigator === 'undefined' ? '' : navigator.userAgent;

export const MAC = agent.includes('Mac');
export const WINDOWS = agent.includes('Windows');

/** The key that starts an app shortcut: Command on a Mac, where Control edits text. */
export function isMod(e: { ctrlKey: boolean; metaKey: boolean }, mac = MAC): boolean {
  return mac ? e.metaKey : e.ctrlKey || e.metaKey;
}

/** Writes keys the way the computer does: `Ctrl+Shift+E` is `⇧⌘E` on a Mac. */
export function keys(text: string, mac = MAC): string {
  if (!mac) return text;
  return text
    .replace(/Alt\+(Left|Right)/g, (_, way: string) => (way === 'Left' ? '⌘[' : '⌘]'))
    .replace(/Ctrl[+ ]Alt[+ ]/g, '⌃⌥')
    .replace(/Ctrl[+ ]Shift[+ ]/g, '⇧⌘')
    .replace(/Ctrl[+ ]/g, '⌘')
    .replace(/Shift[+ ]/g, '⇧')
    .replace(/Alt[+ ]/g, '⌥')
    .replace(/⌘Plus/g, '⌘+')
    .replace(/⌘Minus/g, '⌘-');
}
