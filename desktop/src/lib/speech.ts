// Reads an answer aloud with the computer's own voice.

let speaking = '';
const listeners = new Set<() => void>();
const set = (id: string) => {
  speaking = id;
  for (const fn of listeners) fn();
};

export const speech = {
  subscribe: (fn: () => void) => {
    listeners.add(fn);
    return () => void listeners.delete(fn);
  },
  /** The item being read, or ''. */
  current: () => speaking,
  toggle(id: string, markdown: string): void {
    const was = speaking;
    window.speechSynthesis.cancel();
    set('');
    if (was === id) return;
    const said = new SpeechSynthesisUtterance(spoken(markdown));
    said.onend = said.onerror = () => speaking === id && set('');
    set(id);
    window.speechSynthesis.speak(said);
  },
};

/** What is worth hearing: no code blocks, links by their words, no marks. */
export function spoken(markdown: string): string {
  return markdown
    .replace(/```[\s\S]*?(```|$)/g, ' ')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/^[ \t]*(#{1,6}|>|[-*+]|\d+\.)[ \t]+/gm, '')
    .replace(/^[ \t:|]*-[ \t:|-]*$/gm, '')
    .replace(/[*_`|]/g, ' ')
    .replace(/[ \t]+/g, ' ')
    .replace(/ (?=[.,;:!?\n])/g, '')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}
