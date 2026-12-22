import { describe, expect, it } from 'vitest';
import { isMod, keys } from './platform';

describe('keys per computer', () => {
  it('leaves them alone off a Mac', () => {
    expect(keys('Ctrl+Shift+E', false)).toBe('Ctrl+Shift+E');
  });

  it('writes them in Mac signs', () => {
    expect(keys('Ctrl+Shift+E', true)).toBe('⇧⌘E');
    expect(keys('Hide sidebar (Ctrl+B)', true)).toBe('Hide sidebar (⌘B)');
    expect(keys('Ctrl `', true)).toBe('⌘`');
    expect(keys('Ctrl+Alt+Space', true)).toBe('⌃⌥Space');
    expect(keys('Back (Alt+Left)', true)).toBe('Back (⌘[)');
    expect(keys('Alt+Y / Alt+N', true)).toBe('⌥Y / ⌥N');
    expect(keys('Ctrl+Plus / Ctrl+Minus / Ctrl+0', true)).toBe('⌘+ / ⌘- / ⌘0');
    expect(keys('Ctrl+click on chats', true)).toBe('⌘click on chats');
  });

  it('keeps Control for the text box and the shell on a Mac', () => {
    expect(isMod({ ctrlKey: true, metaKey: false }, true)).toBe(false);
    expect(isMod({ ctrlKey: false, metaKey: true }, true)).toBe(true);
    expect(isMod({ ctrlKey: true, metaKey: false }, false)).toBe(true);
  });
});
