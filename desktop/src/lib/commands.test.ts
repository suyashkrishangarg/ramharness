import { describe, expect, it } from 'vitest';
import { fuzzy, merge, rank } from './commands';

describe('the command list', () => {
  it('puts work first, then skills, and keeps the app\'s own names', () => {
    const list = merge(
      [{ name: 'review', description: 'review the changes. More.' }, { name: 'model', description: 'other' }],
      [{ name: 'pdf', description: 'Make a PDF' }, { name: 'review' }],
    );
    expect(list.slice(0, 3).map((c) => [c.name, c.group, c.desc])).toEqual([
      ['review', 'Tasks', 'Review the changes'],
      ['pdf', 'Skills', 'Make a PDF'],
      ['clear', 'This chat', 'Start a new chat'],
    ]);
    expect(list.filter((c) => c.name === 'model')).toHaveLength(1);
  });
});

describe('matching names', () => {
  it('prefers a file name to a folder that holds the same word', () => {
    expect(rank(['store/readme.md', 'lib/store.ts'], 'store', (x) => x)[0]).toBe('lib/store.ts');
  });
  it('finds letters in order and drops what does not match', () => {
    expect(fuzzy('transcript', 'trpt')).toBeGreaterThan(0);
    expect(rank(['abc', 'xyz'], 'ac', (x) => x)).toEqual(['abc']);
  });
});
