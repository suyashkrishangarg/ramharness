import { describe, expect, it } from 'vitest';
import { words } from '../settings/Connectors';
import { runsPrograms, summary, type Contents } from '../settings/Plugins';

const plain: Contents = { skills: ['a'], commands: [], agents: [], hooks: [], mcp_servers: [], programs: false, monitors: 0 };

describe('plugins', () => {
  it('sums up what a plugin adds', () => {
    expect(summary({ skills: ['a', 'b'], commands: ['/x'], agents: [], hooks: 1, mcp_servers: [] })).toBe('2 skills, 1 command, 1 hook');
  });

  it('knows which plugins start programs', () => {
    expect(runsPrograms(plain)).toBe(false);
    for (const part of [{ hooks: ['Stop: x'] }, { mcp_servers: ['a: b'] }, { programs: true }, { monitors: 1 }]) {
      expect(runsPrograms({ ...plain, ...part })).toBe(true);
    }
  });

  it('keeps a quoted path in a command in one piece', () => {
    expect(words(`npx -y @org/server "C:\\My files\\a b" --root='x y'`)).toEqual(['npx', '-y', '@org/server', 'C:\\My files\\a b', '--root=x y']);
  });
});
