import { expect, test } from 'vitest';
import { slug } from './worktree';

test('names a branch after the first message', () => {
  expect(slug('Fix the header parser, please: it drops lines!')).toBe('fix-the-header-parser-please');
  expect(slug('Überprüfe --die Tests')).toBe('uberprufe-die-tests');
  expect(slug('日本')).toBe('chat');
  expect(slug('a'.repeat(39) + ' bcd')).toBe('a'.repeat(39));
});
