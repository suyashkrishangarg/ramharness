import { describe, expect, it, vi } from 'vitest';
vi.mock('./bridge', () => ({ native: {}, joinPath: (...p: string[]) => p.join('/') }));
import { parsePull, parseStatus, splitDiff, trimLog } from './git';

describe('git status', () => {
  it('reads the branch and every kind of change', () => {
    const text = [
      '# branch.oid abc', '# branch.head fix/headers', '# branch.upstream origin/fix/headers', '# branch.ab +2 -1',
      '1 .M N... 100644 100644 100644 a b src/a file.ts',
      '1 A. N... 000000 100644 100644 a b new.ts',
      '1 .D N... 100644 100644 000000 a b gone.ts',
      '2 R. N... 100644 100644 100644 a b R95 to.ts', 'from.ts',
      'u UU N... 100644 100644 100644 100644 a b c both.ts',
      '? notes.md', '',
    ].join('\0');
    const s = parseStatus(text);
    expect(s).toMatchObject({ name: 'fix/headers', upstream: 'origin/fix/headers', ahead: 2, behind: 1 });
    expect(s.files.map((f) => [f.path, f.state, f.from])).toEqual([
      ['src/a file.ts', 'changed', undefined], ['new.ts', 'added', undefined], ['gone.ts', 'deleted', undefined],
      ['to.ts', 'renamed', 'from.ts'], ['both.ts', 'conflict', undefined], ['notes.md', 'added', undefined],
    ]);
  });
  it('knows a detached head', () => expect(parseStatus('# branch.head (detached)\0').name).toBe(''));
});

it('splits a diff by file, by the name each has now', () => {
  const d = splitDiff(`diff --git a/x y.ts b/x y.ts
index 1..2 100644
--- a/x y.ts\t
+++ b/x y.ts\t
@@ -1 +1 @@
-old
+diff --git is only text here
diff --git a/gone.ts b/gone.ts
deleted file mode 100644
--- a/gone.ts
+++ /dev/null
@@ -1 +0,0 @@
-bye
diff --git a/pic.png b/pic.png
Binary files a/pic.png and b/pic.png differ
`);
  expect([...d.keys()]).toEqual(['x y.ts', 'gone.ts']);
  expect(d.get('x y.ts')).toBe('@@ -1 +1 @@\n-old\n+diff --git is only text here');
});

it('keeps the end of a failed log, without the clutter', () => {
  const log = 'job\tstep\t\uFEFF2026-12-22T00:00:00.1234567Z \x1b[31merror: one\x1b[0m\njob\tstep\t2026-12-22T00:00:01.0Z at a.rs:3';
  expect(trimLog(log, 100)).toBe('error: one\nat a.rs:3');
  expect(trimLog(log, 9)).toBe('…at a.rs:3');
});

it('counts the checks of a pull request', () => {
  const pr = parsePull(JSON.stringify({
    number: 7, title: 't', url: 'u', state: 'OPEN', isDraft: true,
    statusCheckRollup: [{ status: 'COMPLETED', conclusion: 'SUCCESS' }, { status: 'COMPLETED', conclusion: 'FAILURE' }, { status: 'IN_PROGRESS', conclusion: '' }, { state: 'PENDING' }],
  }));
  expect(pr).toMatchObject({ state: 'draft', passed: 1, failed: 1, running: 2 });
});
