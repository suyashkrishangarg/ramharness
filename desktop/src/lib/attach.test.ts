import { describe, expect, it } from 'vitest';
import { cleanTitle, splitFiles, withFiles, withNotes, withWords } from './attach';

describe('attached files', () => {
  it('come back as names, with the message as it was written', () => {
    const prompt = withFiles('Sum this up', [{ name: 'a "b".csv', text: 'x,y\n1,2' }, { name: 'n.txt', text: 'has </attached-file> in it' }]);
    expect(prompt).toContain('x,y\n1,2');
    expect(splitFiles(prompt)).toEqual({ text: 'Sum this up', files: ["a 'b'.csv", 'n.txt'] });
  });
  it('include what VS Code puts before the message', () => {
    const open = '[Active file: src/a.ts (cursor line 3)]\n\nWhat is this?';
    expect(splitFiles(open)).toEqual({ text: 'What is this?', files: ['src/a.ts'] });
    const chosen = '[Active editor context: src/a.ts:1-2]\n```ts\nlet a;\n```\n\nExplain it';
    expect(splitFiles(chosen)).toEqual({ text: 'Explain it', files: ['src/a.ts:1-2'] });
    expect(cleanTitle(chosen)).toBe('Explain it');
    expect(withWords(open, 'And now?')).toBe('[Active file: src/a.ts (cursor line 3)]\n\nAnd now?');
  });
  it('leaves an ordinary message alone', () => {
    expect(splitFiles('hello <b>')).toEqual({ text: 'hello <b>', files: [] });
  });
});

describe('comments on lines', () => {
  it('name the file and the line, after the message or alone', () => {
    const note = { path: 'src/a.ts', line: '  const x = 1;', text: 'Name this better' };
    expect(withNotes('', [note])).toBe('src/a.ts, at "const x = 1;":\nName this better');
    expect(withNotes('Fix these', [note, note]).startsWith('Fix these\n\nsrc/a.ts')).toBe(true);
    expect(withNotes('Hi', [])).toBe('Hi');
  });
});

describe('the first name of a chat', () => {
  it('is the first sentence, cut between words', () => {
    expect(cleanTitle('hi')).toBe('hi');
    expect(cleanTitle('Fix the login page. Then run the tests.')).toBe('Fix the login page');
    expect(cleanTitle('Look at utils.py and tell me what it does')).toBe('Look at utils.py and tell me what it does');
    expect(cleanTitle('The header parser crashes on lines without a colon and keeps empty names')).toBe('The header parser crashes on lines without a colon…');
  });
});
