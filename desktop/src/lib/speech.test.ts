import { expect, it } from 'vitest';
import { spoken } from './speech';

it('says the words and not the marks', () => {
  expect(spoken('## Done\n\n- Fixed `parse` in [headers.py](a/b)\n\n```py\nx = 1\n```\nAll **good**.')).toBe('Done\n\nFixed parse in headers.py\n\nAll good.');
});
