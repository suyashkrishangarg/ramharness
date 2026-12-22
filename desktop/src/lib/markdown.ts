// Markdown to sanitized HTML, with highlighted code blocks.

import { Marked, type Token, type Tokens } from 'marked';
import { mathExtension, mathVersion } from './math';
import DOMPurify from 'dompurify';
import hljs from 'highlight.js/lib/common';

function escape(s: string): string {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

export function highlight(code: string, lang?: string): string {
  try {
    if (lang && hljs.getLanguage(lang)) return hljs.highlight(code, { language: lang, ignoreIllegals: true }).value;
    if (guess && code.length < 20000) return hljs.highlightAuto(code).value;
  } catch {
    /* plain */
  }
  return escape(code);
}

export function languageOf(path: string): string | undefined {
  const ext = path.split('.').pop()?.toLowerCase() ?? '';
  const map: Record<string, string> = {
    rs: 'rust', ts: 'typescript', tsx: 'typescript', js: 'javascript', jsx: 'javascript', mjs: 'javascript',
    py: 'python', go: 'go', java: 'java', kt: 'kotlin', c: 'c', h: 'c', cpp: 'cpp', cc: 'cpp', hpp: 'cpp',
    cs: 'csharp', rb: 'ruby', php: 'php', swift: 'swift', sh: 'bash', bash: 'bash', ps1: 'powershell',
    json: 'json', toml: 'ini', yaml: 'yaml', yml: 'yaml', md: 'markdown', html: 'xml', xml: 'xml',
    css: 'css', scss: 'scss', sql: 'sql', lua: 'lua', r: 'r', dart: 'dart', scala: 'scala',
  };
  return map[ext] ?? (hljs.getLanguage(ext) ? ext : undefined);
}

const marked = new Marked({
  gfm: true,
  breaks: false,
  renderer: {
    code(token: Tokens.Code): string {
      const lang = (token.lang ?? '').trim().split(/\s+/)[0];
      const body = highlight(token.text, lang || undefined);
      return (
        `<div class="code"><div class="code-head"><span>${escape(lang || 'text')}</span>` +
        `<button class="code-copy" data-copy>Copy</button></div>` +
        `<pre><code class="hljs">${body}</code></pre></div>`
      );
    },
    link(token: Tokens.Link): string {
      const text = this.parser.parseInline(token.tokens);
      return `<a href="${escape(token.href)}" data-external title="${escape(token.href)}">${text}</a>`;
    },
  },
});

marked.use(mathExtension);

/** Finished blocks by their source: a reply that grows only renders its last one. */
const rendered = new Map<string, string>();
const RENDERED_MAX = 4000;

/** The guess at an unnamed language reads the code dozens of times: not while it still grows. */
let guess = true;

function draw(tokens: Token[]): string {
  const html = new marked.Parser(marked.defaults).parse(tokens);
  return DOMPurify.sanitize(html, { ADD_ATTR: ['data-copy', 'data-external'] });
}

/** The top-level blocks of `text` as safe HTML. With `growing`, the last one is not kept. */
export function renderBlocks(text: string, growing = false): string[] {
  const tokens = marked.lexer(text);
  // An HTML element can open in one block and close in another.
  const whole = tokens.some((t) => t.type === 'html' || t.type === 'text');
  const links = Object.keys(tokens.links).length ? JSON.stringify(tokens.links) : '';
  const blocks = whole ? [tokens as Token[]] : tokens.filter((t) => t.type !== 'space').map((t) => [t]);
  return blocks.map((block, i) => {
    if (growing && i === blocks.length - 1) {
      guess = false;
      try {
        return draw(block);
      } finally {
        guess = true;
      }
    }
    const key = `${mathVersion()}\n${links}\n${block.map((t) => t.raw).join('')}`;
    let html = rendered.get(key);
    if (html === undefined) {
      html = draw(block);
      if (rendered.size >= RENDERED_MAX) rendered.delete(rendered.keys().next().value as string);
      rendered.set(key, html);
    }
    return html;
  });
}
