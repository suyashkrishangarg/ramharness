// Splits an assistant reply into Markdown, OpenUI (generative UI) and artifact parts.
// The model writes UI in ```openui-lang fences (see scripts/genui-prompt.mjs) and artifacts in
// ````artifact ones (lib/artifacts.ts); an unclosed fence at the end is still streaming.

import { type ArtifactBlock, fenceArtifact } from './artifacts';

export type Part =
  | { kind: 'md'; text: string }
  | { kind: 'ui'; code: string; open: boolean }
  | { kind: 'artifact'; block: ArtifactBlock };

const OPEN = /^( {0,3})(`{3,}|~{3,})\s*([^`]*)$/;

export function splitParts(text: string, ui = true): Part[] {
  const parts: Part[] = [];
  let md: string[] = [];
  const flush = () => {
    if (md.join('').trim()) parts.push({ kind: 'md', text: md.join('\n') });
    md = [];
  };
  const lines = text.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const m = OPEN.exec(lines[i]);
    if (!m) {
      md.push(lines[i]);
      continue;
    }
    const [, , ticks, info] = m;
    const close = new RegExp(`^\\s{0,3}\\${ticks[0]}{${ticks.length},}\\s*$`);
    let end = i + 1;
    while (end < lines.length && !close.test(lines[end])) end++;
    const open = end >= lines.length;
    const body = lines.slice(i + 1, end).join('\n');
    const lang = info.trim().split(/\s+/)[0]?.toLowerCase();
    const block = fenceArtifact(info, body, open);
    if (ui && (lang === 'openui-lang' || lang === 'openui')) {
      flush();
      parts.push({ kind: 'ui', code: body, open });
    } else if (block) {
      flush();
      parts.push({ kind: 'artifact', block });
    } else md.push(...lines.slice(i, end + 1));
    i = end;
  }
  flush();
  return parts;
}

export function artifactBlocks(text: string): ArtifactBlock[] {
  if (!text.includes('```') && !text.includes('~~~')) return [];
  return splitParts(text).flatMap((p) => (p.kind === 'artifact' ? [p.block] : []));
}

/** Whether a reply has anything besides Markdown. */
export function hasParts(text: string): boolean {
  return /(^|\n) {0,3}(`{3,}|~{3,})/.test(text);
}
