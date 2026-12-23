import { useMemo, useState } from 'react';
import { formatTokens } from '../components/common';
import { modelName } from '../lib/models';
import { useStore } from '../lib/store';
import { type Sum, type UsageRow, byDay, chatOf, dayLabel, groupBy, niceTop, sum, total, utcOffset } from '../lib/usage';
import { Loading, Page, Section, useCli } from './parts';

const RANGES = [7, 30, 90] as const;
const GROUPS = { model: 'Model', project: 'Project', chat: 'Chat' } as const;
const SHOWN = 12;

const words = (s: Sum) =>
  `${formatTokens(s.input)} in (${formatTokens(s.cached)} from cache), ${formatTokens(s.output)} out, ${s.calls} ${s.calls === 1 ? 'call' : 'calls'}`;

function Days({ rows, days }: { rows: UsageRow[]; days: number }) {
  const list = useMemo(() => byDay(rows, days), [rows, days]);
  const [at, setAt] = useState<number | null>(null);
  const top = niceTop(Math.max(...list.map((d) => total(d.sum))));
  const now = Math.min(at ?? list.length - 1, list.length - 1);
  const day = list[now];
  const shown = at === null ? null : day;
  return (
    <div className="days">
      <div className="days-note" aria-live="polite">
        {shown ? <><b>{dayLabel(shown.day, true)}</b> {shown.sum.calls ? words(shown.sum) : 'Nothing used'}</> : 'Tokens per day'}
      </div>
      <div className="days-plot">
        {[1, 0.5].map((part) => (
          <span key={part} className="grid-line" style={{ bottom: `${part * 100}%` }}><i>{formatTokens(top * part)}</i></span>
        ))}
        <div
          className="days-cols"
          role="slider"
          tabIndex={0}
          aria-label="Day"
          aria-valuemin={0}
          aria-valuemax={list.length - 1}
          aria-valuenow={now}
          aria-valuetext={`${dayLabel(day.day, true)}: ${day.sum.calls ? words(day.sum) : 'nothing used'}`}
          onKeyDown={(e) => {
            const to = { ArrowLeft: now - 1, ArrowDown: now - 1, ArrowRight: now + 1, ArrowUp: now + 1, Home: 0, End: list.length - 1 }[e.key];
            if (to === undefined) return;
            e.preventDefault();
            setAt(Math.min(Math.max(to, 0), list.length - 1));
          }}
          onFocus={() => setAt(now)}
          onBlur={() => setAt(null)}
          onMouseLeave={() => setAt(null)}
        >
          {list.map((d, i) => (
            <div key={d.day} className={at === i ? 'on' : ''} onMouseEnter={() => setAt(i)}>
              <span style={{ height: total(d.sum) ? `max(2px, ${(total(d.sum) / top) * 100}%)` : 0 }} />
            </div>
          ))}
        </div>
      </div>
      <div className="days-ends"><span>{dayLabel(list[0].day)}</span><span>Today</span></div>
    </div>
  );
}

export function Usage() {
  const s = useStore();
  const [days, setDays] = useState<(typeof RANGES)[number]>(30);
  const [group, setGroup] = useState<keyof typeof GROUPS>('model');
  const [all, setAll] = useState(false);
  const { data, error } = useCli<{ rows: UsageRow[] }>(
    ['usage', '--days', String(days), '--utc-offset', String(utcOffset())],
    [days],
    true,
  );
  const rows = data?.rows ?? [];
  const sums = useMemo(() => sum(rows), [data]);
  const groups = useMemo(
    () =>
      groupBy(rows, (r) => {
        if (group === 'model') return r.model;
        const chat = chatOf(r.session_id);
        return group === 'chat' ? chat : s.homeOf(s.meta[chat]?.project ?? '');
      }),
    [data, group, s.meta],
  );
  const label = (key: string) => {
    if (group === 'model') return modelName(key);
    if (group === 'chat') return s.titleFor(key) || key.slice(0, 8);
    return key ? (s.projects.find((p) => p.path === key)?.name ?? key) : 'No project, or from the command line';
  };
  const most = groups.length ? total(groups[0].sum) : 1;
  return (
    <Page title="Usage" lead="Tokens your chats sent and received, read from the session logs on this computer. Your provider's own page has the bill.">
      <div className="seg usage-range">
        {RANGES.map((n) => (
          <button key={n} className={days === n ? 'on' : ''} aria-pressed={days === n} onClick={() => setDays(n)}>{n} days</button>
        ))}
      </div>
      {!data ? (
        <Loading error={error} />
      ) : !rows.length ? (
        <div className="empty-note">No model calls in the last {days} days.</div>
      ) : (
        <>
          <dl className="tiles">
            <div><dt>Sent</dt><dd>{formatTokens(sums.input)}<span>{Math.round((sums.cached / Math.max(1, sums.input)) * 100)}% from cache</span></dd></div>
            <div><dt>Received</dt><dd>{formatTokens(sums.output)}<span>tokens</span></dd></div>
            <div><dt>Model calls</dt><dd>{sums.calls.toLocaleString()}<span>in {new Set(rows.map((r) => chatOf(r.session_id))).size} chats</span></dd></div>
          </dl>
          <Days rows={rows} days={days} />
          <Section
            title="Where it went"
            action={
              <div className="seg">
                {(Object.keys(GROUPS) as (keyof typeof GROUPS)[]).map((g) => (
                  <button key={g} className={group === g ? 'on' : ''} aria-pressed={group === g} onClick={() => { setGroup(g); setAll(false); }}>{GROUPS[g]}</button>
                ))}
              </div>
            }
          >
            <table className="usage-table">
              <thead><tr><th>{GROUPS[group]}</th><th>Sent</th><th>From cache</th><th>Received</th><th>Calls</th></tr></thead>
              <tbody>
                {groups.slice(0, all ? undefined : SHOWN).map((g) => (
                  <tr key={g.key}>
                    <td title={g.key}>
                      <span>{label(g.key)}</span>
                      <i style={{ width: `${(total(g.sum) / most) * 100}%` }} />
                    </td>
                    <td>{formatTokens(g.sum.input)}</td>
                    <td>{formatTokens(g.sum.cached)}</td>
                    <td>{formatTokens(g.sum.output)}</td>
                    <td>{g.sum.calls.toLocaleString()}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            {!all && groups.length > SHOWN && <button className="btn ghost sm more-rows" onClick={() => setAll(true)}>Show all {groups.length}</button>}
          </Section>
        </>
      )}
    </Page>
  );
}
