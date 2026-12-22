import { expect, it } from 'vitest';
import { IDS, actionFor, keysOf, pressed, refusal } from './shortcuts';

const press = (key: string, on: Partial<Record<'ctrlKey' | 'metaKey' | 'altKey' | 'shiftKey', boolean>> = {}) => ({ key, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...on });

it('writes a key press down the way the list does', () => {
  expect(pressed(press('n', { ctrlKey: true }), false)).toBe('Ctrl+N');
  expect(pressed(press('E', { ctrlKey: true, shiftKey: true }), false)).toBe('Ctrl+Shift+E');
  expect(pressed(press('n', { metaKey: true }), true)).toBe('Ctrl+N');
  expect(pressed(press('Shift', { shiftKey: true }), false)).toBeNull();
});

it('gives every action keys of its own', () => {
  expect(new Set(IDS.map((id) => keysOf(id, {}))).size).toBe(IDS.length);
  for (const id of IDS) expect(refusal(id, keysOf(id, {}), {})).toBe('');
});

it('follows the keys the user chose', () => {
  const chosen = { new: 'Alt+T', files: '' };
  expect(actionFor('Alt+T', chosen)).toBe('new');
  expect(actionFor('Ctrl+N', chosen)).toBeUndefined();
  expect(actionFor('Ctrl+Shift+F', chosen)).toBeUndefined();
  expect(refusal('side', 'Ctrl+K', chosen)).toContain('Search chats');
  expect(refusal('side', 'Q', chosen)).toContain('Ctrl or Alt');
  expect(refusal('side', 'Ctrl+C', chosen)).toContain('something else');
  expect(refusal('side', 'Ctrl+N', chosen)).toBe('');
});
