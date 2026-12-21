import { describe, expect, it } from 'vitest';
import { nextRun } from './schedules';

const at = (y: number, mo: number, d: number, h: number, m: number) => new Date(y, mo - 1, d, h, m).getTime();
// Friday 18 December 2026, 10:00.
const now = at(2026, 12, 18, 10, 0);

describe('nextRun', () => {
  it.each([
    ['hourly', '00:15', 0, at(2026, 12, 18, 10, 15)],
    ['hourly', '00:00', 0, at(2026, 12, 18, 11, 0)],
    ['daily', '09:30', 0, at(2026, 12, 19, 9, 30)],
    ['daily', '18:00', 0, at(2026, 12, 18, 18, 0)],
    ['weekdays', '09:00', 0, at(2026, 12, 21, 9, 0)],
    ['weekly', '08:00', 5, at(2026, 12, 25, 8, 0)],
    ['weekly', '10:00', 5, at(2026, 12, 25, 10, 0)],
  ] as const)('%s at %s', (cadence, time, day, want) => {
    expect(nextRun({ cadence, time, day }, now)).toBe(want);
  });

  it('has none when it is run by hand', () => {
    expect(nextRun({ cadence: 'manual', time: '09:00', day: 0 }, now)).toBeUndefined();
  });
});
