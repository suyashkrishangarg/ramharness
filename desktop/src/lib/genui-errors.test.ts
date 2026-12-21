import { describe, expect, it } from 'vitest';
import { BuiltinActionType, createParser } from '@openuidev/react-lang';
import { openuiLibrary } from '@openuidev/react-ui/genui-lib';
import prompt from './genui-prompt.txt?raw';
import { parseErrors } from './genui-errors';

const parser = createParser(openuiLibrary.toJSONSchema());
const chart = (labels: string) =>
  `root = Stack([chart])\nchart = LineChart(${labels}, [Series("Views", [3, 5, 4])])`;

describe('generative UI errors', () => {
  it('reports a chart dropped for numeric labels', () => {
    const result = parser.parse(chart('[1, 2, 3]'));
    const errors = parseErrors(result);
    expect(errors.length).toBeGreaterThan(0);
    expect(errors.join(' ')).toMatch(/LineChart/);
  });

  it('keeps a chart with string labels, with no errors', () => {
    const result = parser.parse(chart('["1", "2", "3"]'));
    expect(parseErrors(result)).toEqual([]);
    expect(JSON.stringify(result.root)).toContain('LineChart');
  });

  it('leaves out warnings and an empty result', () => {
    expect(parseErrors(null)).toEqual([]);
  });

  it('matches OpenUrl actions by the library value, not the step name', () => {
    expect(BuiltinActionType.OpenUrl).toBe('open_url');
  });
});

describe('generative UI prompt', () => {
  it('says chart labels are quoted strings and blocks stay in the reply', () => {
    expect(prompt).toContain('Chart labels are always quoted strings');
    expect(prompt).toContain('Never save openui-lang to a file');
  });
  it('stays small, since it goes with every turn', () => {
    expect(prompt.length).toBeLessThan(20_000);
  });
});
