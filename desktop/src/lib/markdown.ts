// Markdown to sanitized HTML, with highlighted code blocks.

import { Marked, type Tokens } from 'marked';
import { mathExtension } from './math';
import DOMPurify from 'dompurify';
import hljs from 'highlight.js/lib/common';

function escape(s: string): string {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

export function highlight(code: string, lang?: string): string {
  try {
    if (lang && hljs.getLanguage(lang)) return hljs.highlight(code, { language: lang, ignoreIllegals: true }).value;
    if (code.length < 20000) return hljs.highlightAuto(code).value;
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

export function renderMarkdown(text: string): string {
  const html = marked.parse(text, { async: false }) as string;
  return DOMPurify.sanitize(html, { ADD_ATTR: ['data-copy', 'data-external'] });
}
