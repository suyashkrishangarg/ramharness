import { expect, it } from 'vitest';
import { localUrls } from './preview';

it('finds the pages of local servers, latest first', () => {
  const tool = (output: string) => ({ kind: 'tool', output }) as never;
  expect(localUrls([tool('Local: http://localhost:3000/'), tool('serving on http://0.0.0.0:8000/docs. Docs at https://example.com')])).toEqual([
    'http://localhost:8000/docs', 'http://localhost:3000/',
  ]);
  expect(localUrls([], 'http://localhost.example.com')).toEqual(['http://localhost']);
});
