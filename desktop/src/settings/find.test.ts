import { expect, it } from 'vitest';
import { INDEX, findSettings } from './find';

const source = import.meta.glob<string>('./*.tsx', { query: '?raw', import: 'default', eager: true });

it('lists only settings that are there', () => {
  for (const { file, titles } of INDEX) {
    const page = source[`./${file}.tsx`];
    for (const t of titles) expect(page, `${t} in ${file}`).toMatch(new RegExp(`(title="|title: '|label: ')${t.split('|')[0]}["']`));
  }
});

it('leaves out no row of the general page', () => {
  const page = source['./General.tsx'];
  const rows = [...page.matchAll(/<Row (?:stack )?title="([^"]+)"/g)].map((m) => m[1]);
  const listed = INDEX.filter((x) => x.file === 'General').flatMap((x) => x.titles.map((t) => t.split('|')[0]));
  expect(rows.filter((r) => !listed.includes(r))).toEqual([]);
});

it('finds a setting by its name or by what people call it', () => {
  expect(findSettings('theme')[0]).toEqual({ page: 'general', where: 'General', title: 'Theme' });
  expect(findSettings('dark')[0].title).toBe('Theme');
  expect(findSettings('mcp').map((r) => r.page)).toContain('connectors');
  expect(findSettings('  ')).toEqual([]);
  expect(findSettings('zebra')).toEqual([]);
});
