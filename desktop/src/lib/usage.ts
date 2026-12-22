// What `ramharness usage` reports, added up for the Usage page.

export interface UsageRow {
  session_id: string;
  /** Days since 1970, in local time. */
  day: number;
  model: string;
  calls: number;
  input_tokens: number;
  cached_input_tokens: number;
  output_tokens: number;
}

export interface Sum {
  calls: number;
  input: number;
  cached: number;
  output: number;
}

const DAY = 86_400_000;

export const total = (s: Sum) => s.input + s.output;

/** Minutes east of UTC: what the engine splits days by. */
export const utcOffset = (now = new Date()) => -now.getTimezoneOffset();

export const today = (now = new Date()) => Math.floor((now.getTime() + utcOffset(now) * 60_000) / DAY);

export function dayLabel(day: number, long = false): string {
  return new Date(day * DAY).toLocaleDateString(undefined, {
    timeZone: 'UTC',
    day: 'numeric',
    month: long ? 'long' : 'short',
    ...(long ? { weekday: 'long' } : {}),
  });
}

/** A subagent's session ("<parent>-task-2") counts with the chat that started it. */
export const chatOf = (sessionId: string) => sessionId.replace(/(-task-\d+)+$/, '');

export function sum(rows: UsageRow[]): Sum {
  const out = { calls: 0, input: 0, cached: 0, output: 0 };
  for (const r of rows) {
    out.calls += r.calls;
    out.input += r.input_tokens;
    out.cached += r.cached_input_tokens;
    out.output += r.output_tokens;
  }
  return out;
}

/** Sums per key, largest first. */
export function groupBy(rows: UsageRow[], key: (r: UsageRow) => string): { key: string; sum: Sum }[] {
  const groups = new Map<string, UsageRow[]>();
  for (const r of rows) {
    const k = key(r);
    const list = groups.get(k);
    if (list) list.push(r);
    else groups.set(k, [r]);
  }
  return [...groups]
    .map(([k, list]) => ({ key: k, sum: sum(list) }))
    .sort((a, b) => total(b.sum) - total(a.sum));
}

/** One sum for each of the last `days` days, empty days included. */
export function byDay(rows: UsageRow[], days: number, last = today()): { day: number; sum: Sum }[] {
  return Array.from({ length: days }, (_, i) => {
    const day = last - days + 1 + i;
    return { day, sum: sum(rows.filter((r) => r.day === day)) };
  });
}

/** A round number at or above `n`, for the top of the axis. */
export function niceTop(n: number): number {
  if (n <= 0) return 1;
  const unit = 10 ** Math.floor(Math.log10(n));
  return [1, 2, 4, 5, 10].find((m) => m * unit >= n)! * unit;
}
