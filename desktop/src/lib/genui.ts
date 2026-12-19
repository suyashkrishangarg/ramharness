// Splits an assistant reply into Markdown and OpenUI (generative UI) parts.
// The model writes UI in ```openui-lang fences (see scripts/genui-prompt.mjs);
// an unclosed fence at the end is a UI block still streaming.

import promptText from './genui-prompt.txt?raw';

export const GENUI_PROMPT = promptText;

export type Part = { kind: 'md'; text: string } | { kind: 'ui'; code: string; open: boolean };

const FENCE = /^```(openui-lang|openui)\s*$/;

export function splitParts(text: string): Part[] {
  const parts: Part[] = [];
  const lines = text.split('\n');
  let md: string[] = [];
  let ui: string[] | null = null;
  for (const line of lines) {
    if (ui === null) {
      if (FENCE.test(line.trim())) {
        if (md.length) parts.push({ kind: 'md', text: md.join('\n') });
        md = [];
        ui = [];
      } else md.push(line);
    } else if (line.trim() === '```') {
      parts.push({ kind: 'ui', code: ui.join('\n'), open: false });
      ui = null;
    } else ui.push(line);
  }
  if (ui !== null) parts.push({ kind: 'ui', code: ui.join('\n'), open: true });
  if (md.join('').trim()) parts.push({ kind: 'md', text: md.join('\n') });
  return parts;
}

export function hasUi(text: string): boolean {
  return /^```(openui-lang|openui)\s*$/m.test(text);
}
