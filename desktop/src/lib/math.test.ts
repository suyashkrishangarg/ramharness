import { Marked } from 'marked';
import { expect, it } from 'vitest';
import { loadMath, mathExtension } from './math';

const md = new Marked(mathExtension);
const html = (text: string) => md.parse(text, { async: false }) as string;

it('shows the source until KaTeX is there', () => {
  expect(html('$x^2$')).toContain('>x^2</span>');
});

it('draws inline and display math', async () => {
  await loadMath();
  expect(html('The $n$ log $n$ bound')).toContain('aria-label="n"');
  expect(html('so \\(x^2\\) holds')).toContain('katex');
  expect(html('$$\n\\sum_{i=1}^n i\n$$')).toContain('math-block');
  expect(html('\\[ a = b \\]')).toContain('math-block');
});

it('leaves money and code alone', () => {
  expect(html('It costs $5 and $10 a month')).not.toContain('katex');
  expect(html('`$HOME` and `$PATH`')).not.toContain('katex');
});

it('escapes what it puts in the label', () => {
  expect(html('$a<b"$')).toContain('aria-label="a&lt;b&quot;"');
});
