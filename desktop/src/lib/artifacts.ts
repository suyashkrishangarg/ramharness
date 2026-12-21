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
The app shows some output in a panel beside the chat. For a page, small app, SVG drawing, diagram or document the user will look at or keep (not for a snippet or a short answer), write a block:
\`\`\`\`artifact id="short-name" title="Plain title" type="html"
...the whole thing...
\`\`\`\`
type is html (one self-contained file: inline CSS and JS, no network), svg, mermaid or markdown. Use four backticks. To change one, write it again with the same id. When it belongs in the project, write it as a file instead; the panel shows that too. Do not repeat its contents in your text.`;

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
