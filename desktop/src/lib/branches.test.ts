import { describe, expect, it } from 'vitest';
import { branchAt, family, isListed, versions } from './branches';
import type { SessionMeta } from './chat';

describe('versions of a chat', () => {
  // a: the chat. b: its message 1 edited. c: b's message 1 edited again. d: b's message 2 edited.
  const meta: Record<string, SessionMeta> = { a: {}, other: {}, s: { side: 'd' } };
  meta.b = { branch: branchAt(meta, 'a', 1, 1) };
  meta.c = { branch: branchAt(meta, 'b', 1, 2) };
  meta.d = { branch: branchAt(meta, 'b', 2, 3) };

  it('puts an edit of an edit beside the first', () => {
    expect(meta.c.branch).toEqual({ of: 'a', turn: 1, at: 2 });
    expect(versions(meta, 'c', 1)).toEqual({ ids: ['a', 'b', 'c'], at: 2 });
  });

  it('looks through copied messages to where they were written', () => {
    expect(versions(meta, 'd', 0)).toEqual({ ids: ['a'], at: 0 });
    expect(versions(meta, 'd', 1)).toEqual({ ids: ['a', 'b', 'c'], at: 1 });
    expect(versions(meta, 'd', 2)).toEqual({ ids: ['b', 'd'], at: 1 });
    expect(versions(meta, 'a', 2)).toEqual({ ids: ['a'], at: 0 });
  });

  it('lists one version, and never a side chat', () => {
    const listed = (m: typeof meta) => Object.keys(m).filter((id) => isListed(m, id));
    expect(listed(meta)).toEqual(['a', 'other']);
    expect(listed({ ...meta, a: { shown: 'd' } })).toEqual(['other', 'd']);
  });

  it('knows everything that belongs to a chat', () => {
    expect(family(meta, 'c').sort()).toEqual(['a', 'b', 'c', 'd', 's']);
    expect(family(meta, 'other')).toEqual(['other']);
  });
});
