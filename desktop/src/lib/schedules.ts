// Scheduled tasks: a prompt the app sends on its own in a new chat. They run while the app is
// open; one that came due while it was closed runs once when it opens again.

import type { PermissionMode } from './settings';

export type Cadence = 'hourly' | 'daily' | 'weekdays' | 'weekly' | 'manual';

export interface Schedule {
  id: string;
  name: string;
  prompt: string;
  project: string;
  /** '' uses the default model. */
  model: string;
  mode: PermissionMode;
  cadence: Cadence;
  /** "HH:MM", local time. Hourly uses the minutes. */
  time: string;
  /** For weekly: 0 is Sunday. */
  day: number;
  enabled: boolean;
  nextAt?: number;
  runs: { at: number; sessionId: string }[];
}

export const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];

/** The first moment after `after` that `s` is due; undefined for one run by hand. */
export function nextRun(s: Pick<Schedule, 'cadence' | 'time' | 'day'>, after: number): number | undefined {
  if (s.cadence === 'manual') return undefined;
  const [h, m] = s.time.split(':').map(Number);
  const at = new Date(after);
  at.setSeconds(0, 0);
  if (s.cadence === 'hourly') {
    at.setMinutes(m);
    while (at.getTime() <= after) at.setHours(at.getHours() + 1);
    return at.getTime();
  }
  at.setHours(h, m);
  const fits = () =>
    at.getTime() > after &&
    (s.cadence !== 'weekdays' || (at.getDay() > 0 && at.getDay() < 6)) &&
    (s.cadence !== 'weekly' || at.getDay() === s.day);
  // Whole days by the calendar, so a clock change does not move the time.
  for (let i = 0; i < 9 && !fits(); i++) {
    at.setDate(at.getDate() + 1);
    at.setHours(h, m);
  }
  return at.getTime();
}

export function describe(s: Schedule): string {
  switch (s.cadence) {
    case 'hourly':
      return `Every hour at :${s.time.slice(3)}`;
    case 'daily':
      return `Every day at ${s.time}`;
    case 'weekdays':
      return `Weekdays at ${s.time}`;
    case 'weekly':
      return `${DAYS[s.day]}s at ${s.time}`;
    default:
      return 'Only when you run it';
  }
}
