import { describe, expect, it } from 'vitest';
import { fuzzy, rank } from './commands';

describe('matching names', () => {
  it('prefers a file name to a folder that holds the same word', () => {
    expect(rank(['store/readme.md', 'lib/store.ts'], 'store', (x) => x)[0]).toBe('lib/store.ts');
  });
  it('finds letters in order and drops what does not match', () => {
    expect(fuzzy('transcript', 'trpt')).toBeGreaterThan(0);
    expect(rank(['abc', 'xyz'], 'ac', (x) => x)).toEqual(['abc']);
  });
});
