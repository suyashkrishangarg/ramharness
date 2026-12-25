import { relativeTo, shortPath } from './bridge';
import { describe, expect, it } from 'vitest';
import { collect, dress } from './artifacts';
import { artifactBlocks, splitParts } from './genui';
import type { Item } from './transcript';

const said = (text: string, streaming = false): Item => ({ kind: 'assistant', id: text.slice(0, 9), text, streaming });
const wrote = (path: string, change: 'write' | 'edit'): Item => ({
  kind: 'tool', id: path + change, callId: path, tool: change, args: {}, summary: '', status: 'done', output: '',
  change: change === 'write' ? { kind: 'write', path, content: 'x' } : { kind: 'edit', path, oldString: 'a', newString: 'b' },
});

describe('artifacts in a reply', () => {
  it('reads the block, code fences inside it and all', () => {
    const text = 'Here:\n````artifact id="Notes" title="My notes" type="markdown"\n# Hi\n```js\n1\n```\n````\nDone.';
    const parts = splitParts(text);
    expect(parts.map((p) => p.kind)).toEqual(['md', 'artifact', 'md']);
    expect(artifactBlocks(text)[0]).toEqual({ id: 'notes', title: 'My notes', kind: 'markdown', content: '# Hi\n```js\n1\n```', open: false });
  });

  it('takes a whole page or a diagram written as plain code, and leaves snippets alone', () => {
    const kinds = (t: string) => artifactBlocks(t).map((b) => [b.kind, b.title]);
    expect(kinds('```html\n<!DOCTYPE html><title>Clock</title>\n```')).toEqual([['html', 'Clock']]);
    expect(kinds('```mermaid\ngraph TD; A-->B\n```')).toEqual([['mermaid', 'Diagram']]);
    expect(kinds('```html\n<b>bold</b>\n```\n```js\nlet a\n```')).toEqual([]);
  });

  it('keeps ordinary code fences whole, with their language', () => {
    expect(splitParts('a\n```js\nlet x\n```\nb')).toEqual([{ kind: 'md', text: 'a\n```js\nlet x\n```\nb' }]);
  });
});

describe('collect', () => {
  it('makes the same id a new version and marks one still being written', () => {
    const v = (n: number, end = '\n````') => `\`\`\`\`artifact id="a" title="A" type="html"\n<p>${n}</p>${end}`;
    const [a] = collect([said(v(1)), said(v(2, ''), true)], artifactBlocks);
    expect(a).toMatchObject({ versions: ['<p>1</p>', '<p>2</p>'], open: true });
  });

  it('lists pages the chat wrote to files, not files it only edited', () => {
    const list = collect([wrote('site/index.html', 'write'), wrote('README.md', 'edit'), wrote('site/index.html', 'edit'), wrote('a.py', 'write')], artifactBlocks);
    expect(list).toEqual([
      { id: 'file:site/index.html', title: 'index.html', kind: 'html', versions: [], open: false, path: 'site/index.html', madeBy: 'site/index.htmlwrite', revision: 2 },
    ]);
  });
});

describe('relativeTo', () => {
  it.each([
    ['C:\\code\\app', 'C:\\code\\app\\src\\a.ts', 'src/a.ts'],
    ['C:\\code\\app', 'c:/code/app/a.ts', 'a.ts'],
    ['C:\\code\\app', 'C:\\code\\apple\\a.ts', 'C:\\code\\apple\\a.ts'],
    ['/home/x', '/home/x/a.ts', 'a.ts'],
    ['/home/x', 'cargo test', 'cargo test'],
  ])('%s and %s', (root, path, want) => expect(relativeTo(root, path)).toBe(want));
});

describe('shortPath', () => {
  it.each([
    ['C:\\code\\app', 'C:\\code\\app\\src\\deep\\er\\still\\a.ts', 'src/deep/er/still/a.ts'],
    ['C:\\code\\app', 'D:\\work\\other\\src\\lib\\a.ts', '…/src/lib/a.ts'],
    ['/home/x', '/etc/hosts', '/etc/hosts'],
    ['/home/x', 'cargo test --workspace', 'cargo test --workspace'],
  ])('%s and %s', (root, path, want) => expect(shortPath(root, path)).toBe(want));
});

describe('dress', () => {
  const themed = (html: string) => dress(html, true, (name) => `[${name}]`);
  it('styles a bare page after its doctype', () => {
    expect(themed('<!DOCTYPE html><h1>Hi</h1>')).toMatch(/^<!DOCTYPE html><style>:root\{color-scheme:dark.*background:\[--bg\].*<\/style><h1>Hi<\/h1>$/s);
  });
  it.each(['<style>p{}</style>', '<p style="color:red">x</p>', '<link rel="stylesheet" href="a.css">', '<canvas></canvas>'])('leaves %s alone', (html) => {
    expect(themed(html)).toBe(html);
  });
});
