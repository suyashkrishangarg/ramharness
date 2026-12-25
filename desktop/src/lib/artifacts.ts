// Artifacts: things worth keeping from a chat (a page, a drawing, a diagram, a document), shown
// beside it. They come from two places: a block the model writes in its reply, and a page or
// document it writes to a file. The same id, or the same file, again is a new version.

import { type Item, patchPaths } from './transcript';

export type ArtifactKind = 'html' | 'svg' | 'mermaid' | 'markdown';

export interface ArtifactBlock {
  id: string;
  title: string;
  kind: ArtifactKind;
  content: string;
  /** Still being written. */
  open: boolean;
}

export interface Artifact {
  id: string;
  title: string;
  kind: ArtifactKind;
  /** Oldest first. A file keeps one entry; its text is read from the disk. */
  versions: string[];
  open: boolean;
  /** Set for a file, relative to the project. */
  path?: string;
  /** The tool call that wrote the file first. */
  madeBy?: string;
  /** How often the file changed in this chat, so the view knows to read it again. */
  revision?: number;
}

/** What the model is told. Kept short: it goes with every call. */
export const ARTIFACTS_PROMPT = `# Artifacts
The app shows some output in a panel beside the chat. For a page, small app, SVG drawing, diagram or document the user will look at or keep (not for a snippet or a short answer), write a block in your reply (there is no artifact tool to call):
\`\`\`\`artifact id="short-name" title="Plain title" type="html"
...the whole thing...
\`\`\`\`
type is html (one self-contained file: inline CSS and JS, no network), svg, mermaid or markdown. Use four backticks. To change one, write it again with the same id. Make each thing once: a file you write (.html, .svg, .md) shows in the panel by itself, so it needs no block. Prefer the block; write a file when the user asks for one or it belongs in their project. Do not repeat its contents in your text.`;

export const KIND_NAMES: Record<ArtifactKind, string> = { html: 'Page', svg: 'Drawing', mermaid: 'Diagram', markdown: 'Document' };
export const EXTENSIONS: Record<ArtifactKind, string> = { html: 'html', svg: 'svg', mermaid: 'mmd', markdown: 'md' };

const TYPES: Record<string, ArtifactKind> = {
  html: 'html', 'text/html': 'html', page: 'html', svg: 'svg', 'image/svg+xml': 'svg',
  mermaid: 'mermaid', diagram: 'mermaid', markdown: 'markdown', md: 'markdown', 'text/markdown': 'markdown', document: 'markdown',
};

export function slug(text: string): string {
  return text.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 60) || 'artifact';
}

function pageTitle(content: string): string {
  return /<title[^>]*>([^<]{1,120})<\/title>/i.exec(content)?.[1].trim() ?? '';
}

/** Reads a fence's info string; undefined when the block is ordinary code. */
export function fenceArtifact(info: string, content: string, open: boolean): ArtifactBlock | undefined {
  const lang = info.trim().split(/\s+/)[0]?.toLowerCase() ?? '';
  if (lang === 'artifact') {
    const attr = (name: string) => new RegExp(`\\b${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|(\\S+))`).exec(info)?.slice(1).find((v) => v !== undefined);
    const kind = TYPES[(attr('type') ?? '').toLowerCase()] ?? guess(content);
    const title = attr('title') || pageTitle(content) || KIND_NAMES[kind];
    return { id: slug(attr('id') || title), title, kind, content, open };
  }
  // Models also write a whole page or drawing as plain code: worth showing too.
  const head = content.trimStart().slice(0, 200).toLowerCase();
  if ((lang === 'html' || lang === '') && /^(<!doctype html|<html[\s>])/.test(head)) {
    const title = pageTitle(content) || 'Page';
    return { id: slug(title), title, kind: 'html', content, open };
  }
  if ((lang === 'svg' || lang === 'xml' || lang === 'html') && /^(<\?xml[^>]*>\s*)?<svg[\s>]/.test(head)) {
    const title = pageTitle(content) || 'Drawing';
    return { id: slug(title), title, kind: 'svg', content, open };
  }
  if (lang === 'mermaid') return { id: 'diagram', title: 'Diagram', kind: 'mermaid', content, open };
  return undefined;
}

function guess(content: string): ArtifactKind {
  const head = content.trimStart().toLowerCase();
  if (head.startsWith('<svg') || head.startsWith('<?xml')) return 'svg';
  if (head.startsWith('<')) return 'html';
  return /^(graph|flowchart|sequencediagram|classdiagram|statediagram|erdiagram|gantt|pie|mindmap|timeline)\b/.test(head) ? 'mermaid' : 'markdown';
}

export function fileKind(path: string): ArtifactKind | undefined {
  const ext = /\.([a-z0-9]+)$/i.exec(path)?.[1].toLowerCase();
  return ({ html: 'html', htm: 'html', svg: 'svg', mmd: 'mermaid', mermaid: 'mermaid', md: 'markdown', markdown: 'markdown' } as Record<string, ArtifactKind>)[ext ?? ''];
}

/** `blocks` splits a reply into its artifact blocks (lib/genui.ts); passed in to keep this file
 * free of the reply format. */
export function collect(items: Item[], blocks: (text: string) => ArtifactBlock[]): Artifact[] {
  const found = new Map<string, Artifact>();
  for (const it of items) {
    if (it.kind === 'assistant') {
      for (const b of blocks(it.text)) {
        const known = found.get(b.id);
        if (known && !known.path) {
          known.versions.push(b.content);
          Object.assign(known, { title: b.title, kind: b.kind, open: b.open && it.streaming });
        } else found.set(b.id, { id: b.id, title: b.title, kind: b.kind, versions: [b.content], open: b.open && it.streaming });
      }
    } else if (it.kind === 'tool' && it.status === 'done' && it.change) {
      const change = it.change;
      const paths = change.kind === 'patch' ? patchPaths(change.patch) : [change.path];
      for (const path of paths) {
        const kind = fileKind(path);
        const key = `file:${path}`;
        const known = found.get(key);
        // Only files the chat wrote whole: an edit to the README is a change, not an artifact.
        const whole = change.kind === 'write' || (change.kind === 'patch' && change.patch.includes(`*** Add File: ${path}`));
        if (known) known.revision = (known.revision ?? 1) + 1;
        else if (kind && whole) {
          found.set(key, { id: key, title: path.split(/[\\/]/).pop()!, kind, versions: [], open: false, path, madeBy: it.id, revision: 1 });
        }
      }
    }
  }
  return [...found.values()];
}

const TOKENS = ['bg', 'raised', 'line-strong', 'text', 'muted', 'accent', 'on-accent', 'sea-text'] as const;

/**
 * Gives a page with no styling of its own the app's look, so it is not raw browser controls on
 * white. A page that brings any styles is left exactly as it was written.
 */
export function dress(html: string, dark: boolean, token: (name: string) => string): string {
  if (/<style|\sstyle\s*=|<link\b[^>]*stylesheet|<svg|<canvas|tailwind|\.style\b|cssText/i.test(html)) return html;
  const v = Object.fromEntries(TOKENS.map((name) => [name, token(`--${name}`)])) as Record<(typeof TOKENS)[number], string>;
  const css = `:root{color-scheme:${dark ? 'dark' : 'light'};accent-color:${v.accent}}
body{margin:0;padding:24px;background:${v.bg};color:${v.text};font:15px/1.6 "Segoe UI Variable Text","Segoe UI",system-ui,sans-serif}
h1,h2,h3{line-height:1.25;font-weight:600}a{color:${v['sea-text']}}small{color:${v.muted}}
input:not([type=range],[type=checkbox],[type=radio],[type=color]),select,textarea,button{font:inherit;color:inherit;background:${v.raised};border:1px solid ${v['line-strong']};border-radius:6px;padding:6px 10px}
button{cursor:pointer}button[type=submit]{background:${v.accent};color:${v['on-accent']};border-color:transparent}
table{border-collapse:collapse}th,td{text-align:left;padding:7px 12px;border-bottom:1px solid ${v['line-strong']}}`;
  const doctype = /^\s*<!doctype[^>]*>/i.exec(html)?.[0] ?? '';
  return `${doctype}<style>${css}</style>${html.slice(doctype.length)}`;
}
