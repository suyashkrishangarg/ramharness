// Math in replies: $x$, \(x\), $$x$$ and \[x\], drawn with KaTeX.

import katex from 'katex';
import type { MarkedExtension, TokenizerAndRendererExtension, Tokens } from 'marked';
import 'katex/dist/katex.min.css';

function draw(tex: string, display: boolean): string {
  const html = katex.renderToString(tex, { displayMode: display, throwOnError: false, trust: false, output: 'html' });
  const label = tex.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
  return `<span class="math${display ? ' math-block' : ''}" role="math" aria-label="${label}">${html}</span>`;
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
