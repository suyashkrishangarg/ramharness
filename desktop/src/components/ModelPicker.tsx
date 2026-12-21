// Picks a model, and how it answers. One popup for the message box and Settings: search every
// model your providers offer, star the ones you use, set the effort and the temperature.

import { useEffect, useMemo, useRef, useState } from 'react';
import { EFFORTS, type Effort, type ModelInfo, matches, modelName, providerName, providerOf } from '../lib/models';
import { type Chat, store, useStore } from '../lib/store';
import { formatTokens, useDismiss } from './common';
import * as Icon from './icons';

const PREVIEW = 5;

interface Row {
  key: string;
  route: string;
  info?: ModelInfo;
}
interface Group {
  key: string;
  label: string;
  note?: string;
  rows: Row[];
  more: number;
}

function useGroups(query: string, current: string, expanded: Set<string>): Group[] {
  const s = useStore();
  return useMemo(() => {
    const groups: Group[] = [];
    const q = query.trim();
    const row = (route: string, key: string): Row => ({ key: `${key}/${route}`, route, info: s.modelInfo(route) });
    const starred = s.settings.favoriteModels;
    const mine = (starred.includes(current) || !current ? starred : [current, ...starred]).filter(
      (r) => s.readiness(r) !== 'missing' && (!q || matches(r, s.modelInfo(r), q)),
    );
    if (mine.length) groups.push({ key: 'mine', label: 'Yours', rows: mine.map((r) => row(r, 'mine')), more: 0 });
    for (const p of s.catalog) {
      if (!p.configured) continue;
      const all = p.models.filter((m) => !q || matches(`${p.name}:${m.id}`, m, q));
      if (!all.length) {
        // A local server that is not running is not worth a line unless asked for.
        if (p.error && p.error !== 'not running' && !q) groups.push({ key: p.name, label: providerName(p.name), note: p.error, rows: [], more: 0 });
        continue;
      }
      const limit = expanded.has(p.name) ? all.length : q ? 30 : PREVIEW;
      groups.push({
        key: p.name,
        label: providerName(p.name),
        rows: all.slice(0, limit).map((m) => row(`${p.name}:${m.id}`, p.name)),
        more: Math.max(0, all.length - limit),
      });
    }
    // A name typed in full works even when no list has it.
    if (/^[a-z]+:\S+$/.test(q) && !groups.some((g) => g.rows.some((r) => r.route === q))) {
      groups.push({ key: 'typed', label: 'As typed', rows: [row(q, 'typed')], more: 0 });
    }
    return groups;
  }, [query, current, expanded, s.catalog, s.settings.favoriteModels, s.keys]);
}

function facts(info: ModelInfo | undefined): string {
  const out: string[] = [];
  if (info?.context_window) out.push(`${formatTokens(info.context_window)} context`);
  if (info?.reasoning) out.push('thinks');
  if (info?.vision) out.push('sees images');
  if (info?.free) out.push('free');
  return out.join(' · ');
}

export function ModelPicker({
  current,
  onPick,
  onClose,
  chat,
  up = true,
}: {
  current: string;
  onPick: (route: string) => void;
  onClose: () => void;
  /** With a chat, its effort and temperature show below the list. */
  chat?: Chat;
  up?: boolean;
}) {
  const s = useStore();
  const [query, setQuery] = useState('');
  const [sel, setSel] = useState(0);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const ref = useDismiss<HTMLDivElement>(true, onClose);
  const list = useRef<HTMLDivElement>(null);
  const groups = useGroups(query, current, expanded);
  const rows = groups.flatMap((g) => g.rows);
  const locked = s.catalog.filter((p) => !p.configured);

  useEffect(() => void s.loadCatalog(), []);
  useEffect(() => {
    list.current?.querySelector('.model-row.sel')?.scrollIntoView({ block: 'nearest' });
  }, [sel]);

  const pick = (route: string) => {
    if (s.readiness(route) === 'missing') {
      s.toast(`Add a ${providerName(route)} key first.`);
      s.openSettings('keys');
    } else onPick(route);
    onClose();
  };

  return (
    <div className={`pop picker ${up ? 'up' : 'down'}`} ref={ref} role="dialog" aria-label="Choose a model">
      <div className="picker-search">
        <Icon.Search size={15} />
        <input
          autoFocus
          placeholder="Search models"
          aria-label="Search models"
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setSel(0);
          }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown') { e.preventDefault(); setSel(Math.min(sel + 1, rows.length - 1)); }
            if (e.key === 'ArrowUp') { e.preventDefault(); setSel(Math.max(sel - 1, 0)); }
            if (e.key === 'Enter' && rows[sel]) { e.preventDefault(); pick(rows[sel].route); }
          }}
        />
        <button className="icon-btn sm" title="Refresh the list" disabled={s.catalogLoading} onClick={() => void s.loadCatalog(true)}>
          {s.catalogLoading ? <span className="spin" /> : <Icon.Retry size={14} />}
        </button>
      </div>
      <div className="picker-list" ref={list}>
        {groups.map((g) => (
          <div key={g.key} role="group" aria-label={g.label}>
            <div className="pop-label">{g.label}</div>
            {g.note && <div className="picker-note">{g.note}</div>}
            {g.rows.map((r) => {
              const i = rows.indexOf(r);
              const star = s.settings.favoriteModels.includes(r.route);
              const detail = facts(r.info);
              return (
                <div key={r.key} className={`model-row ${i === sel ? 'sel' : ''} ${r.route === current ? 'on' : ''}`} onMouseEnter={() => setSel(i)}>
                  <button className="pick" title={r.route} onClick={() => pick(r.route)}>
                    <span>{modelName(r.route)}</span>
                    <span className="d">
                      {g.key === 'mine' || g.key === 'typed' ? providerName(r.route) : r.info?.id}
                      {detail && ` · ${detail}`}
                    </span>
                  </button>
                  {r.route === current && <Icon.Check size={15} className="tick" />}
                  <button
                    className={`star ${star ? 'on' : ''}`}
                    title={star ? 'Remove from yours' : 'Keep in yours'}
                    aria-pressed={star}
                    onClick={() => s.toggleFavorite(r.route)}
                  >
                    <Icon.Star size={14} filled={star} />
                  </button>
                </div>
              );
            })}
            {g.more > 0 && (
              <button className="picker-more" onClick={() => setExpanded(new Set([...expanded, g.key]))}>
                {g.more} more from {g.label}
              </button>
            )}
          </div>
        ))}
        {!rows.length && (
          <div className="picker-note">{s.catalogLoading ? 'Asking your providers…' : query ? 'No model matches. A full name works too, like ollama:qwen3.5:4b.' : 'Add a key to see its models.'}</div>
        )}
        {!query && locked.length > 0 && (
          <button
            className="picker-more"
            onClick={() => {
              s.openSettings('keys');
              onClose();
            }}
          >
            Add a key for {locked.map((p) => providerName(p.name)).join(', ')}
          </button>
        )}
      </div>
      {chat && (
        <ModelTuning
          route={current}
          effort={chat.effort}
          temperature={chat.temperature}
          ignored={chat.transcript.ignored}
          onChange={(patch) => void s.setModelSettings(chat, patch)}
        />
      )}
    </div>
  );
}

/** Effort and temperature, with what each step means. */
export function ModelTuning({
  route,
  effort,
  temperature,
  ignored = [],
  onChange,
}: {
  route: string;
  effort: Effort;
  temperature: number | null;
  ignored?: string[];
  onChange: (patch: { effort?: Effort; temperature?: number | null }) => void;
}) {
  const none = store.modelInfo(route)?.reasoning === false || providerOf(route) === 'echo';
  const [temp, setTemp] = useState(temperature);
  useEffect(() => setTemp(temperature), [temperature]);
  const feel = temp === null ? "The model's own default" : temp <= 0.3 ? 'Steady: best for code and facts' : temp <= 1 ? 'Balanced' : 'Loose: more surprising, less exact';
  return (
    <div className="tuning">
      <div className="tune-row">
        <span className="tune-label">Effort</span>
        <span className="d">
          {none ? 'This model does not think first' : ignored.includes('effort') ? 'This model does not take an effort' : EFFORTS.find((e) => e.id === effort)!.desc}
        </span>
      </div>
      <div className="seg effort" role="radiogroup" aria-label="Effort">
        {EFFORTS.map((e) => (
          <button key={e.id} role="radio" aria-checked={effort === e.id} disabled={none} title={e.desc} className={effort === e.id ? 'on' : ''} onClick={() => onChange({ effort: e.id })}>
            {e.label}
          </button>
        ))}
      </div>
      <div className="tune-row">
        <span className="tune-label">Temperature</span>
        <span className="d">{ignored.includes('temperature') ? 'This model does not take a temperature' : feel}</span>
      </div>
      <div className="temp">
        <input
          type="range"
          min={0}
          max={2}
          step={0.1}
          value={temp ?? 1}
          className={temp === null ? 'auto' : ''}
          aria-label="Temperature"
          aria-valuetext={temp === null ? 'Auto' : String(temp)}
          onChange={(e) => setTemp(Number(e.target.value))}
          onPointerUp={() => temp !== null && onChange({ temperature: temp })}
          onKeyUp={() => temp !== null && onChange({ temperature: temp })}
        />
        <button className={`temp-value ${temp === null ? '' : 'set'}`} title={temp === null ? 'Set by the model' : 'Back to auto'} onClick={() => onChange({ temperature: null })}>
          {temp === null ? 'Auto' : temp.toFixed(1)}
          {temp !== null && <Icon.X size={11} />}
        </button>
      </div>
    </div>
  );
}
