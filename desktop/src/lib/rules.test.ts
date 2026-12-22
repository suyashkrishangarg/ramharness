import { expect, it } from 'vitest';
import { listsOf, ruleLabel, rulesOf, splitRules } from './rules';

it('splits rules at commas outside brackets', () => {
  expect(splitRules('Bash(git log a,b), Read,, ')).toEqual(['Bash(git log a,b)', 'Read']);
  expect(splitRules('')).toEqual([]);
});

it('goes to rows and back', () => {
  const rows = rulesOf('Read, Bash(git log:*)', 'WebFetch');
  expect(rows[0]).toEqual({ allow: false, text: 'WebFetch' });
  expect(listsOf([...rows, { allow: true, text: 'Read' }])).toEqual({ allowedTools: 'Read, Bash(git log:*)', disallowedTools: 'WebFetch' });
});

it('says a rule in words', () => {
  expect(ruleLabel('Bash(git status:*)')).toBe('Commands: git status:*');
  expect(ruleLabel('read')).toBe('Reading files');
  expect(ruleLabel('mcp__github')).toBe('mcp__github');
});
