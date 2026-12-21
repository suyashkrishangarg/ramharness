import { expect, test } from 'vitest';
import { byDay, chatOf, groupBy, niceTop, sum, type UsageRow } from './usage';

const row = (session_id: string, day: number, model: string, input_tokens: number): UsageRow => ({
  session_id, day, model, input_tokens, calls: 1, cached_input_tokens: 2, output_tokens: 1,
});
const rows = [row('a', 10, 'x', 5), row('a-task-1', 10, 'y', 50), row('b', 12, 'x', 7)];

test('adds up, and counts a subagent with its chat', () => {
  expect(sum(rows)).toEqual({ calls: 3, input: 62, cached: 6, output: 3 });
  expect(groupBy(rows, (r) => chatOf(r.session_id)).map((g) => [g.key, g.sum.input])).toEqual([['a', 55], ['b', 7]]);
  expect(chatOf('a-task-1-task-2')).toBe('a');
});

test('keeps days without use', () => {
  expect(byDay(rows, 4, 12).map((d) => d.sum.input)).toEqual([0, 55, 0, 7]);
});

test('rounds the axis up to a plain number', () => {
  expect([0, 7, 10, 34, 45, 180_000].map(niceTop)).toEqual([1, 10, 10, 40, 50, 200_000]);
});
