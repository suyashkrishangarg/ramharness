// Math in replies: $x$, \(x\), $$x$$ and \[x\], drawn with KaTeX.

import type { MarkedExtension, TokenizerAndRendererExtension, Tokens } from 'marked';

let katex: typeof import('katex').default | null = null;
let loading: Promise<void> | null = null;
let version = 0;
const waiting = new Set<() => void>();

/** Fetches KaTeX, a quarter of the app's code, when the first formula appears. */
export function loadMath(): Promise<void> {
  loading ??= Promise.all([import('katex'), import('katex/dist/katex.min.css')]).then(([m]) => {
    katex = m.default;
    version++;
    for (const fn of waiting) fn();
  });
  return loading;
}

/** Goes up once formulas can be drawn: what was rendered before is out of date. */
export const mathVersion = (): number => version;
export function onMath(fn: () => void): () => void {
  waiting.add(fn);
  return () => waiting.delete(fn);
}

function draw(tex: string, display: boolean): string {
  if (!katex) void loadMath();
  const html = katex?.renderToString(tex, { displayMode: display, throwOnError: false, trust: false, output: 'html' });
  const label = tex.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
  return `<span class="math${display ? ' math-block' : ''}" role="math" aria-label="${label}">${html ?? label}</span>`;
}

const block: TokenizerAndRendererExtension = {
  name: 'mathBlock',
  level: 'block',
  start: (src) => /\$\$|\\\[/.exec(src)?.index,
  tokenizer(src) {
    const m = /^(?:\$\$([\s\S]+?)\$\$|\\\[([\s\S]+?)\\\])[ \t]*(?:\n|$)/.exec(src);
    return m ? { type: 'mathBlock', raw: m[0], text: (m[1] ?? m[2]).trim() } : undefined;
  },
  renderer: (token) => draw((token as Tokens.Generic).text as string, true),
};

const inline: TokenizerAndRendererExtension = {
  name: 'mathInline',
  level: 'inline',
  start: (src) => /\$|\\\(|\\\[/.exec(src)?.index,
  tokenizer(src) {
    const display = /^(?:\$\$([^$]+?)\$\$|\\\[([^\n]+?)\\\])/.exec(src);
    if (display) return { type: 'mathInline', raw: display[0], text: (display[1] ?? display[2]).trim(), display: true };
    // "$5 and $10" is money: no space just inside the dollars, and no digit after them.
    const m = /^(?:\$(?!\s)((?:\\.|[^$\\\n])+?)(?<!\s)\$(?!\d)|\\\(([^\n]+?)\\\))/.exec(src);
    return m ? { type: 'mathInline', raw: m[0], text: (m[1] ?? m[2]).trim(), display: false } : undefined;
  },
  renderer: (token) => draw((token as Tokens.Generic).text as string, (token as Tokens.Generic).display === true),
};

export const mathExtension: MarkedExtension = { extensions: [block, inline] };
