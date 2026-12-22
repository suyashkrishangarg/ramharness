import { test } from 'node:test';
import assert from 'node:assert/strict';
import { join } from 'node:path';

require(join(__dirname, '..', '..', 'media', 'markdown.js'));

type Node = string | { tag: string; kids: Node[]; href?: string; lang?: string; start?: number };
const { parse } = (globalThis as unknown as { rhMarkdown: { parse(text: string): Node[] } }).rhMarkdown;

/** A short written form of the tree, to compare. */
function show(node: Node): string {
  return typeof node === 'string' ? node : `<${node.tag}>${node.kids.map(show).join('')}</${node.tag}>`;
}
const html = (text: string) => parse(text).map(show).join('');

test('a reply becomes paragraphs, marks, lists and code', () => {
  assert.equal(html('Use `a_b*c` in **bold _now_**.'), '<p>Use <code>a_b*c</code> in <strong>bold <em>now</em></strong>.</p>');
  assert.equal(html('snake_case_name and 2 * 3 * 4'), '<p>snake_case_name and 2 * 3 * 4</p>');
  assert.equal(html('Two:\n- one\n- two\n  - inner\n\nEnd'), '<p>Two:</p><ul><li>one</li><li>two<ul><li>inner</li></ul></li></ul><p>End</p>');
  assert.equal(html('1. a\n\n2. b'), '<ol><li>a</li><li>b</li></ol>');
  assert.equal(html('# Top\ntext'), '<h3>Top</h3><p>text</p>');
  assert.equal(html('| a | b |\n|---|---|\n| 1 | `x` |'), '<table><tr><th>a</th><th>b</th></tr><tr><td>1</td><td><code>x</code></td></tr></table>');
  assert.equal(html('> quoted\n> more\n\n---'), '<blockquote><p>quoted\nmore</p></blockquote><hr></hr>');
});

test('code that is still being written shows as code', () => {
  assert.deepEqual(parse('```js\nconst a = 1;\n# not a title'), [{ tag: 'pre', lang: 'js', kids: ['const a = 1;\n# not a title'] }]);
});

test('markup stays text, and only web addresses become links', () => {
  assert.equal(html('<img src=x onerror=alert(1)>'), '<p><img src=x onerror=alert(1)></p>');
  assert.deepEqual(parse('<b>hi</b>'), [{ tag: 'p', kids: ['<b>hi</b>'] }]);
  assert.equal(html('[run](command:evil) [doc](https://a.b/c)'), '<p>[run](command:evil) <a>doc</a></p>');
  assert.equal(html('See https://a.b/c.'), '<p>See <a>https://a.b/c</a>.</p>');
});

test('odd input ends', () => {
  for (const text of ['- ', '-', '  - a\n- b', '1. a\n- b\n   c', '|', '```', '>', '* * *', '- a\n\n\n\n- b\n\n  c']) html(text);
});
